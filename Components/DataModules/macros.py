import pandas as pd

def engineer_infl_exp_features(df: pd.DataFrame):
    df = df.copy().set_index("date").sort_index()

    # ----- TERM-STRUCTURE SHAPE -----
    df["slope_5_10"]  = df["market_10_year"] - df["market_5_year"]
    df["slope_1_5"]   = df["market_5_year"]  - df["model_1_year"]
    df["curv_mkt"]    = (df["market_10_year"] + df["model_1_year"]) / 2 - df["market_5_year"]

    # ----- MODEL-MARKET GAPS & PREMIA -----
    for h in ["5_year", "10_year"]:
        df[f"gap_{h}"]      = df[f"model_{h}"]  - df[f"market_{h}"]
        df[f"riskprem_{h}"] = df[f"market_{h}"] - df[f"model_{h}"]

    # Forward-anchor drift
    df["anchor_drift"] = df["forward_years_5_to_10"] - df["model_10_year"]

    # ----- CALENDAR FEATURES -----
    return df.reset_index()


    features = ['slope_5_10','slope_1_5','curv_mkt','gap_5_year','gap_10_year','riskprem_5_year','riskprem_10_year','anchor_drift']