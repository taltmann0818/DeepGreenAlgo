# restart image

import logging, os, tempfile, yaml
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import azure.functions as func
import pandas as pd
from azure.identity import ManagedIdentityCredential
from azure.ai.ml import MLClient
from azure.ai.ml.entities._inputs_outputs import Input
from azure.storage.blob import BlobServiceClient, ContentSettings

from Models.Tempus_tft.datamodule import DataModule
from Components.porfolio_manager import PortfolioManagerAgent

# -----------------
# App‑level settings
# -----------------
SUB_ID          = os.environ["AZURE_SUBSCRIPTION_ID"]
RG_NAME         = os.environ["AZURE_ML_RG"]
WS_NAME         = os.environ["AZURE_ML_WS"]
MODEL_NAME      = os.environ.get("TFT_MODEL_NAME", "tft-tempusv3")
BATCH_ENDPOINT  = os.environ.get("TFT_BATCH_ENDPOINT", "tft-batch-endpoint")
BLOB_NAME       = os.environ["BLOB_NAME"]
BLOB_KEY        = os.environ["BLOB_KEY"]
BLOB_CONTAINER  = os.environ.get("BLOB_CONTAINER", "batchinputs")
BLOB_PREFIX     = "tft-batch-inputs"

# Settings for the DataModule
DAYS            = int(os.environ.get("DATA_DAYS", 252))
SAMPLE_SIZE     = int(os.environ.get("DATA_SAMPLE_SIZE", 100))
SIZE_FILTER     = int(5.0)

# ETL Performance Optimization Settings
ENABLE_OPTIMIZATIONS = os.environ.get("ENABLE_ETL_OPTIMIZATIONS", "true").lower() == "true"
ENABLE_RATE_LIMITING = os.environ.get("ENABLE_RATE_LIMITING", "true").lower() == "true"
MAX_CONCURRENT_REQUESTS = int(os.environ.get("MAX_CONCURRENT_REQUESTS", 5))
RATE_LIMIT_PER_MINUTE = int(os.environ.get("RATE_LIMIT_PER_MINUTE", 20))
ENABLE_STREAMING = os.environ.get("ENABLE_STREAMING", "true").lower() == "true"
MEMORY_THRESHOLD_MB = int(os.environ.get("MEMORY_THRESHOLD_MB", 500))
CHUNK_SIZE = int(os.environ.get("CHUNK_SIZE", 1000))

# robin-stocks API credentials
RH_USERNAME  = os.environ.get('RH_USERNAME')
RH_PASSWORD = os.environ.get('RH_PASSWORD')

def _parse_constants(cfg: dict) -> dict:
    """Translate YAML → dict expected by Tempus/TFT pipeline."""
    ds = cfg["dataset_parameters"]["value"]
    return {
        "ENCODER_LEN":       ds["max_encoder_length"],
        "DECODER_LEN":       ds["min_prediction_length"],
        "GROUP_IDS":         ["Ticker"],
        "TARGET":            "Close",
        "TIME_IDX":          "time_idx",
        "STATIC_CATS":       ds["static_categoricals"],
        "TV_UNKNOWN_REAL":   ds["time_varying_unknown_reals"],
        "TV_KNOWN_REAL":     ds["time_varying_known_reals"],
        "ALLOW_MISSING":     bool(cfg.get("allow_missing", True)),
        "ONNX_MODEL_PATH":   str(cfg["onnx_model_name"]["value"]),
        "EXEC_PROVIDER":     cfg.get("execution_provider", "CPUExecutionProvider"),
        "BATCH_SIZE":        int(cfg["batch_size"]["value"]),
        "NUM_WORKERS":       int(cfg.get("num_workers", 0)),
        "SAMPLE_SIZE":       1000,
    }

def _get_latest_model(ml_client, model_name: str):
    """Return the highest-version Model asset for the given name."""
    models = [m for m in ml_client.models.list(name=model_name) if getattr(m, "version", None)]
    if not models:
        raise RuntimeError(f"No model called '{model_name}' is registered.")

    def _version_key(v):
        parts = str(v).split(".")
        key = []
        for p in parts:
            try:
                key.append((0, int(p)))
            except ValueError:
                key.append((1, p))
        return tuple(key)

    latest = max(models, key=lambda m: _version_key(m.version))
    return ml_client.models.get(name=model_name, version=latest.version)

def _get_current_positions(manager):
    if manager is not None:
        current_positions = manager.get_current_positions()
        current_position_tickers = list(current_positions.keys())
        return current_position_tickers
    else:
        logging.warning("Unable to pull current positions from Robinhood.")
        return None

def main(mytimer: func.TimerRequest) -> None:          # Azure Functions entry‑point
    t_start = datetime.now(ZoneInfo("America/New_York"))
    logging.info("Daily batch kick-off @ %s", t_start.isoformat())

    try:
        # Start Robinhood client for pulling account data
        rh_client = PortfolioManagerAgent(
            rh_username=RH_USERNAME,
            rh_password=RH_PASSWORD
        )

        # Check to see if the market is open
        #today = datetime.now().strftime("%Y-%m-%d")
        #if not rh_client.client.market.get_market_hours('XNYS',today)['is_open']:
        #    logging.info("Market is closed. No trades will be made today.")
        #    return

        # Connect to AzureML & download model artifacts -------------
        cred = ManagedIdentityCredential()
        ml_client = MLClient(
            cred,
            subscription_id=SUB_ID,
            resource_group_name=RG_NAME,
            workspace_name=WS_NAME,
        )

        model_tmp = Path(tempfile.mkdtemp())
        model = _get_latest_model(ml_client, MODEL_NAME)       # latest version
        ml_client.models.download(name=model.name,
                                  version=model.version,
                                  download_path=model_tmp)
        
        logging.info("═ Contents of %s", model_tmp)
        for root, dirs, files in os.walk(model_tmp):
            rel_root = Path(root).relative_to(model_tmp)
            indent   = "│   " * len(rel_root.parts)
            for d in dirs:
                logging.info("%s├── %s/", indent, d)
            for f in files:
                logging.info("%s└── %s", indent, f)

        cfg_path = model_tmp / f"{MODEL_NAME}/onnx_bundle/config.yaml"
        if not cfg_path.exists():
            raise FileNotFoundError(f"{cfg_path} missing in model artefacts.")
        with open(cfg_path, "r", encoding="utf-8") as fh:
            cfg_yaml = yaml.safe_load(fh)

        constants = _parse_constants(cfg_yaml)
        logging.info(f"Config file loaded and parsed at {cfg_path}")

        # Build today’s feature frame -------------------------------
        current_position_tickers = _get_current_positions(rh_client)

        dm = DataModule(
            config=constants, 
            days=DAYS, 
            sample_size=SAMPLE_SIZE,
            enable_optimizations=ENABLE_OPTIMIZATIONS,
            enable_rate_limiting=ENABLE_RATE_LIMITING,
            max_concurrent_requests=MAX_CONCURRENT_REQUESTS,
            rate_limit_per_minute=RATE_LIMIT_PER_MINUTE,
            enable_streaming=ENABLE_STREAMING,
            memory_threshold_mb=MEMORY_THRESHOLD_MB,
            chunk_size=CHUNK_SIZE
        )
        
        logging.info(f"ETL Optimizations enabled: {ENABLE_OPTIMIZATIONS}")
        logging.info(f"Rate limiting enabled: {ENABLE_RATE_LIMITING}")
        logging.info(f"Max concurrent requests: {MAX_CONCURRENT_REQUESTS}")
        
        batch_df: pd.DataFrame = dm.prepare_data(current_position_tickers=current_position_tickers)
        
        file_name = f"batch_{t_start.date()}.parquet"
        local_parquet = model_tmp / file_name
        batch_df.to_parquet(local_parquet, index=False)

        # Upload to blob storage for consumption by batch endpoint ------------------------------------
        blob_service = BlobServiceClient(account_url=f"https://{BLOB_NAME}.blob.core.windows.net", credential=BLOB_KEY)
        container = blob_service.get_container_client(BLOB_CONTAINER)
        folder_name = f"batch_{t_start.date()}"
        blob_path = f"{BLOB_PREFIX}/{folder_name}/{file_name}"

        with open(local_parquet, "rb") as fh:
            container.upload_blob(
                name=blob_path,
                data=fh,
                overwrite=True,
                content_settings=ContentSettings(content_type="application/parquet"),
            )
        logging.info("Parquet uploaded to blob: %s", blob_path)

        # Kick off the batch endpoint -------------------------------
        ml_client.batch_endpoints.invoke(
            endpoint_name=BATCH_ENDPOINT,
            job_name=f"batch_{t_start.date()}",
            inputs={
                "input_data": Input(
                    type="uri_folder",
                    path=f"azureml://datastores/workspaceblobstore/paths/{BLOB_PREFIX}/{folder_name}",
                    description="Batch input data",
                )
            },
        )
        logging.info("Batch job submitted")

    except Exception as exc:
        logging.exception("Daily batch failed: %s", exc)
        raise