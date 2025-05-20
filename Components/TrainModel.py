import torch
import numpy as np
import pandas as pd

def torchscript_predict(model_path, input_df, device, window_size, target_col='shifted_prices', prediction_mode=False):
    # Load the TorchScript model
    loaded_model = torch.jit.load(model_path,map_location=device)
    loaded_model = loaded_model.to(device)
    loaded_model.eval()

    predictions = []
    dates = []
    tickers = []
    if not prediction_mode:
        actuals = []

    for i in range(window_size, len(input_df)):
        # Get date, actual value, and ticker for the current index
        date = input_df.index[i]
        ticker = input_df['Ticker'].iloc[i] if 'Ticker' in input_df.columns else None

        if not prediction_mode:
            actual = input_df[target_col].iloc[i] if target_col in input_df.columns else None

        # Get a sequence
        if prediction_mode:
            values = input_df.drop(columns=['Ticker']).values.astype(np.float32)
        elif not prediction_mode:
            values = input_df.drop(columns=['Ticker',target_col]).values.astype(np.float32)
        input_window = values[i - window_size:i]
        input_tensor = torch.tensor(input_window, dtype=torch.float32, device=device).unsqueeze(0)

        # Predict the next value based on the previous window
        pred = loaded_model(input_tensor)
        # Handle different output shapes
        if pred.dim() > 1:
            pred = pred[:, -1, 0] if pred.size(1) > 1 and pred.size(2) > 0 else pred.squeeze()
        pred_value = pred.detach().cpu().numpy().item()

        predictions.append(pred_value)
        dates.append(date)
        tickers.append(ticker)
        if not prediction_mode:
            actuals.append(actual)

    # Create DataFrame with predictions
    if not prediction_mode:
        preds_df = pd.DataFrame({
            'Ticker': tickers,
            'Actual': actuals,
            'Predicted': predictions
        },index=dates)
    else:
        preds_df = pd.DataFrame({
            'Ticker': tickers,
            'Predicted': predictions
        },index=dates)

    return preds_df