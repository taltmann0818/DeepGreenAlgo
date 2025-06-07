import pandas as pd
from functools import lru_cache
from Components.azureSQL import fetch_sql_data

@lru_cache(maxsize=None)
def load_threshold_matrix(table: str) -> pd.DataFrame:
    """Load a threshold matrix from Azure SQL, caching by table name."""
    df = fetch_sql_data(table)
    # ensure the SIC code column becomes the index for lookups
    code_col = df.columns[0]
    return df.set_index(code_col)
