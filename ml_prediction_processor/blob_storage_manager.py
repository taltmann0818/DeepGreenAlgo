"""
Blob Storage Manager for ML Prediction Trading Function

This module handles downloading ML prediction files from Azure Blob Storage
and cleanup operations for temporary files.
"""

import os
import logging
import pandas as pd
from typing import List, Optional, Dict, Any
from datetime import datetime, timedelta
from azure.storage.blob import BlobServiceClient, BlobClient, ContainerClient
from azure.core.exceptions import ResourceNotFoundError, ClientAuthenticationError
import io

logger = logging.getLogger(__name__)


class BlobStorageManager:
    """
    Manages Azure Blob Storage operations for ML prediction files
    
    This class handles downloading prediction parquet files by run ID,
    listing files for cleanup, and deleting temporary files after processing.
    """
    
    def __init__(self, blob_name: Optional[str] = None, blob_key: Optional[str] = None):
        """
        Initialize BlobStorageManager with Azure Blob Storage connection
        
        Args:
            blob_name: Azure Storage account name. If None, will use BLOB_NAME environment variable
            blob_key: Azure Storage account key. If None, will use BLOB_KEY environment variable
        """
        self.blob_name = blob_name or os.environ.get('BLOB_NAME')
        self.blob_key = blob_key or os.environ.get('BLOB_KEY')
        
        if not self.blob_name:
            raise ValueError("Azure Storage account name is required. Set BLOB_NAME environment variable.")
        if not self.blob_key:
            raise ValueError("Azure Storage account key is required. Set BLOB_KEY environment variable.")
        
        try:
            account_url = f"https://{self.blob_name}.blob.core.windows.net"
            self.blob_service_client = BlobServiceClient(account_url=account_url, credential=self.blob_key)
            logger.info("BlobStorageManager initialized successfully")
        except Exception as e:
            logger.error(f"Failed to initialize BlobStorageManager: {str(e)}")
            raise
    
    def download_predictions(self, run_id: str, container_name: str, blob_path: Optional[str] = None) -> pd.DataFrame:
        """
        Download ML predictions parquet file by run ID
        
        This method locates and downloads the predictions.parquet file for a specific
        ML run ID from Azure Blob Storage and returns it as a pandas DataFrame.
        
        Args:
            run_id: The ML run ID to download predictions for
            container_name: The blob storage container name
            blob_path: Optional specific blob path. If None, will search for predictions file
            
        Returns:
            pandas.DataFrame: The predictions data loaded from parquet file
            
        Raises:
            ResourceNotFoundError: If the predictions file cannot be found
            ValueError: If the downloaded file is invalid or empty
            Exception: For other blob storage or data loading errors
        """
        try:
            logger.info(f"Downloading predictions for run_id: {run_id} from container: {container_name}")
            
            # Get container client
            container_client = self.blob_service_client.get_container_client(container_name)
            
            # Determine blob path for predictions file
            if blob_path:
                # Use provided blob path
                predictions_blob_path = blob_path
                if not predictions_blob_path.endswith('.parquet'):
                    # Append predictions.parquet if not already specified
                    predictions_blob_path = f"{blob_path.rstrip('/')}/predictions.parquet"
            else:
                # Search for predictions file using common naming patterns
                predictions_blob_path = self._find_predictions_file(container_client, run_id)
            
            logger.info(f"Attempting to download blob: {predictions_blob_path}")
            
            # Download the blob
            blob_client = container_client.get_blob_client(predictions_blob_path)
            
            # Check if blob exists
            if not blob_client.exists():
                raise ResourceNotFoundError(f"Predictions file not found: {predictions_blob_path}")
            
            # Download blob data
            blob_data = blob_client.download_blob()
            blob_bytes = blob_data.readall()
            
            if not blob_bytes:
                raise ValueError(f"Downloaded predictions file is empty: {predictions_blob_path}")
            
            logger.info(f"Successfully downloaded {len(blob_bytes)} bytes from {predictions_blob_path}")
            
            # Load parquet data into DataFrame
            try:
                predictions_df = pd.read_parquet(io.BytesIO(blob_bytes))
                
                # Validate DataFrame
                if predictions_df.empty:
                    raise ValueError("Predictions DataFrame is empty after loading")
                
                # Log basic info about the predictions
                logger.info(f"Loaded predictions DataFrame: {predictions_df.shape[0]} rows, {predictions_df.shape[1]} columns")
                logger.info(f"Predictions columns: {list(predictions_df.columns)}")
                
                # Validate required columns (basic validation)
                required_columns = ['Ticker']  # Minimum required column
                missing_columns = [col for col in required_columns if col not in predictions_df.columns]
                if missing_columns:
                    logger.warning(f"Missing expected columns in predictions: {missing_columns}")
                
                return predictions_df
                
            except Exception as e:
                logger.error(f"Failed to load parquet data: {str(e)}")
                raise ValueError(f"Invalid parquet file format: {str(e)}")
            
        except ResourceNotFoundError as e:
            logger.error(f"Predictions file not found for run_id {run_id}: {str(e)}")
            raise
        except ClientAuthenticationError as e:
            logger.error(f"Authentication failed for blob storage: {str(e)}")
            raise
        except Exception as e:
            logger.error(f"Unexpected error downloading predictions for run_id {run_id}: {str(e)}")
            raise
    
    def _find_predictions_file(self, container_client: ContainerClient, run_id: str) -> str:
        """
        Find the predictions file for a given run ID using common naming patterns
        
        Args:
            container_client: Azure Container Client
            run_id: The ML run ID to search for
            
        Returns:
            str: The blob path to the predictions file
            
        Raises:
            ResourceNotFoundError: If no predictions file is found
        """
        # Common naming patterns for ML prediction files
        search_patterns = [
            f"{run_id}/predictions.parquet",
            f"runs/{run_id}/predictions.parquet",
            f"outputs/{run_id}/predictions.parquet",
            f"{run_id}/outputs/predictions.parquet",
            f"batch-inference/{run_id}/predictions.parquet",
            f"{run_id}/batch-inference/predictions.parquet"
        ]
        
        logger.info(f"Searching for predictions file using patterns: {search_patterns}")
        
        # Try each pattern
        for pattern in search_patterns:
            try:
                blob_client = container_client.get_blob_client(pattern)
                if blob_client.exists():
                    logger.info(f"Found predictions file at: {pattern}")
                    return pattern
            except Exception as e:
                logger.debug(f"Pattern {pattern} not found: {str(e)}")
                continue
        
        # If no pattern matches, try listing blobs with run_id prefix
        try:
            logger.info(f"Searching for blobs with run_id prefix: {run_id}")
            blob_list = container_client.list_blobs(name_starts_with=run_id)
            
            for blob in blob_list:
                if blob.name.endswith('predictions.parquet'):
                    logger.info(f"Found predictions file via prefix search: {blob.name}")
                    return blob.name
                    
        except Exception as e:
            logger.warning(f"Error during prefix search: {str(e)}")
        
        # If still not found, raise error
        raise ResourceNotFoundError(f"No predictions.parquet file found for run_id: {run_id}")
    
    def list_run_files(self, run_id: str, container_name: str) -> List[str]:
        """
        List all files associated with a specific ML run for cleanup purposes
        
        This method identifies all temporary files that should be cleaned up
        after processing, including the predictions file and any associated data files.
        
        Args:
            run_id: The ML run ID to list files for
            container_name: The blob storage container name
            
        Returns:
            List[str]: List of blob paths associated with the run
            
        Raises:
            Exception: For blob storage access errors
        """
        try:
            logger.info(f"Listing files for run_id: {run_id} in container: {container_name}")
            
            container_client = self.blob_service_client.get_container_client(container_name)
            run_files = []
            
            # Search for files with run_id prefix
            try:
                blob_list = container_client.list_blobs(name_starts_with=run_id)
                
                for blob in blob_list:
                    run_files.append(blob.name)
                    logger.debug(f"Found file for cleanup: {blob.name}")
                    
            except Exception as e:
                logger.warning(f"Error listing blobs with prefix {run_id}: {str(e)}")
            
            # Also search common directory patterns
            t_start = datetime.now(ZoneInfo("America/New_York"))
            search_prefixes = [
                f"azureml/{run_id}",
                f"azureml/{run_id}-setup",
                f"tft-batch-inputs/batch_{t_start.date()}"
            ]
            
            for prefix in search_prefixes:
                try:
                    blob_list = container_client.list_blobs(name_starts_with=prefix)
                    
                    for blob in blob_list:
                        if blob.name not in run_files:  # Avoid duplicates
                            run_files.append(blob.name)
                            logger.debug(f"Found file for cleanup (prefix {prefix}): {blob.name}")
                            
                except Exception as e:
                    logger.debug(f"No files found with prefix {prefix}: {str(e)}")
                    continue
            
            # Filter for relevant file types (optional - could clean up all files)
            relevant_extensions = ['.parquet', '.csv', '.json', '.pkl', '.txt','.py']
            filtered_files = []
            
            for file_path in run_files:
                if any(file_path.lower().endswith(ext) for ext in relevant_extensions):
                    filtered_files.append(file_path)
                else:
                    logger.debug(f"Skipping file with non-relevant extension: {file_path}")
            
            logger.info(f"Found {len(filtered_files)} files for cleanup (run_id: {run_id})")
            return filtered_files
            
        except Exception as e:
            logger.error(f"Error listing files for run_id {run_id}: {str(e)}")
            raise
    
    def cleanup_run_files(self, run_id: str, container_name: str, 
                         file_list: Optional[List[str]] = None) -> Dict[str, Any]:
        """
        Delete temporary files associated with a specific ML run
        
        This method cleans up temporary files after successful processing to minimize
        storage costs. It can delete a specific list of files or auto-discover files to clean.
        
        Args:
            run_id: The ML run ID to clean up files for
            container_name: The blob storage container name
            file_list: Optional list of specific files to delete. If None, will auto-discover
            
        Returns:
            Dict[str, Any]: Cleanup results with success/failure counts and details
            
        Raises:
            Exception: For critical blob storage access errors
        """
        cleanup_results = {
            'run_id': run_id,
            'container_name': container_name,
            'files_deleted': [],
            'files_failed': [],
            'total_files': 0,
            'success_count': 0,
            'failure_count': 0,
            'cleanup_time': datetime.utcnow().isoformat()
        }
        
        try:
            logger.info(f"Starting cleanup for run_id: {run_id}")
            
            # Get list of files to delete
            if file_list is None:
                file_list = self.list_run_files(run_id, container_name)
            
            cleanup_results['total_files'] = len(file_list)
            
            if not file_list:
                logger.info(f"No files found for cleanup (run_id: {run_id})")
                return cleanup_results
            
            container_client = self.blob_service_client.get_container_client(container_name)
            
            # Delete each file
            for file_path in file_list:
                try:
                    blob_client = container_client.get_blob_client(file_path)
                    
                    # Check if blob exists before attempting deletion
                    if blob_client.exists():
                        blob_client.delete_blob()
                        cleanup_results['files_deleted'].append(file_path)
                        cleanup_results['success_count'] += 1
                        logger.info(f"Deleted file: {file_path}")
                    else:
                        logger.warning(f"File not found for deletion: {file_path}")
                        cleanup_results['files_failed'].append({
                            'file_path': file_path,
                            'error': 'File not found'
                        })
                        cleanup_results['failure_count'] += 1
                        
                except Exception as e:
                    error_msg = f"Failed to delete {file_path}: {str(e)}"
                    logger.error(error_msg)
                    cleanup_results['files_failed'].append({
                        'file_path': file_path,
                        'error': str(e)
                    })
                    cleanup_results['failure_count'] += 1
            
            # Log cleanup summary
            logger.info(f"Cleanup completed for run_id {run_id}: "
                       f"{cleanup_results['success_count']} deleted, "
                       f"{cleanup_results['failure_count']} failed")
            
            return cleanup_results
            
        except Exception as e:
            logger.error(f"Critical error during cleanup for run_id {run_id}: {str(e)}")
            cleanup_results['files_failed'].append({
                'file_path': 'CLEANUP_OPERATION',
                'error': f"Critical cleanup error: {str(e)}"
            })
            cleanup_results['failure_count'] += 1
            
            # Don't raise exception for cleanup failures - log and continue
            return cleanup_results
    
    def get_blob_metadata(self, blob_path: str, container_name: str) -> Dict[str, Any]:
        """
        Get metadata for a specific blob (useful for debugging and validation)
        
        Args:
            blob_path: The blob path to get metadata for
            container_name: The blob storage container name
            
        Returns:
            Dict[str, Any]: Blob metadata including size, last modified, etc.
        """
        try:
            container_client = self.blob_service_client.get_container_client(container_name)
            blob_client = container_client.get_blob_client(blob_path)
            
            if not blob_client.exists():
                raise ResourceNotFoundError(f"Blob not found: {blob_path}")
            
            properties = blob_client.get_blob_properties()
            
            metadata = {
                'blob_path': blob_path,
                'container_name': container_name,
                'size_bytes': properties.size,
                'last_modified': properties.last_modified.isoformat() if properties.last_modified else None,
                'content_type': properties.content_settings.content_type if properties.content_settings else None,
                'etag': properties.etag,
                'creation_time': properties.creation_time.isoformat() if properties.creation_time else None
            }
            
            logger.info(f"Retrieved metadata for blob: {blob_path}")
            return metadata
            
        except Exception as e:
            logger.error(f"Error getting metadata for blob {blob_path}: {str(e)}")
            raise