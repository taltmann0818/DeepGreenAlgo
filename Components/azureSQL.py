import os
import urllib
import pandas as pd
from sqlalchemy import create_engine, MetaData, Table, select, text
from sqlalchemy.exc import OperationalError, TimeoutError, DBAPIError
import time
from sqlalchemy.exc import OperationalError
import logging

def upload_data_sql(
    data_to_upload: pd.DataFrame,
    table_name: str,
    chunksize: int = 100,
    max_retries: int = 5,
    initial_delay: int = 10,
    backoff_factor: float = 1.5
):
    conn_str = os.environ["DEEPGREEN_SQL_ODBC"]

    delay = initial_delay
    for attempt in range(1, max_retries + 1):
        try:
            engine = create_engine(
                f"mssql+pyodbc:///?odbc_connect={urllib.parse.quote_plus(conn_str)}",
                connect_args={"timeout": 30},
                pool_pre_ping=True,
                pool_recycle=25 * 60
            )

            # Upload the dataframe to SQL
            data_to_upload.to_sql(
                name=table_name,
                con=engine,
                if_exists='append',  # 'replace' if you want to overwrite, 'append' to add to existing
                index=False,
                chunksize=chunksize
            )

            return

        except Exception as e:
            # If it's a DBAPIError, try to extract the tracing ID for your logs
            tracing_id = None
            if hasattr(e, "orig") and getattr(e.orig, "args", None):
                # e.orig.args might be a tuple like (sqlstate, message)
                msg = e.orig.args[1] if len(e.orig.args) > 1 else str(e.orig)
                if "session tracing ID" in msg:
                    # crude parse for the GUID in braces
                    start = msg.find("{")
                    end = msg.find("}", start)
                    tracing_id = msg[start : end + 1] if start != -1 and end != -1 else None

            logging.warning(
                "Attempt %d/%d failed (%s)%s. Retrying in %ds…",
                attempt,
                max_retries,
                e,
                f" [tracing_id={tracing_id}]" if tracing_id else "",
                delay
            )

            if attempt == max_retries:
                raise RuntimeError(
                    f"Unable to fetch '{table_name}' after {max_retries} attempts"
                ) from e

            # Dispose pool to clear any dead connections, then wait
            engine.dispose()
            time.sleep(delay)
            delay = int(delay * backoff_factor)

    # Should never reach here
    raise RuntimeError("Unexpected exit from retry loop")


def fetch_sql_data(
    table_name: str,
    max_retries: int = 12,
    initial_delay: int = 10,
    backoff_factor: float = 1.5
) -> pd.DataFrame:
    """
    Fetch all rows from `table_name`, retrying on cold-start or not-available errors.
    Raises RuntimeError if final attempt still fails.
    """
    conn_str = os.environ["DEEPGREEN_SQL_ODBC"]

    delay = initial_delay
    for attempt in range(1, max_retries + 1):
        try:
            engine = create_engine(
                f"mssql+pyodbc:///?odbc_connect={urllib.parse.quote_plus(conn_str)}",
                connect_args={"timeout": 30},
                pool_pre_ping=True,
                pool_recycle=25 * 60
            )
            metadata = MetaData()
            table = Table(table_name, metadata, autoload_with=engine)

            with engine.connect() as conn:
                result = conn.execute(select(table))
                df = pd.DataFrame(result.fetchall(), columns=result.keys())
                return df

        except (OperationalError, TimeoutError, DBAPIError) as e:
            # If it's a DBAPIError, try to extract the tracing ID for your logs
            tracing_id = None
            if hasattr(e, "orig") and getattr(e.orig, "args", None):
                # e.orig.args might be a tuple like (sqlstate, message)
                msg = e.orig.args[1] if len(e.orig.args) > 1 else str(e.orig)
                if "session tracing ID" in msg:
                    # crude parse for the GUID in braces
                    start = msg.find("{")
                    end = msg.find("}", start)
                    tracing_id = msg[start : end + 1] if start != -1 and end != -1 else None

            logging.warning(
                "Attempt %d/%d failed (%s)%s. Retrying in %ds…",
                attempt,
                max_retries,
                e,
                f" [tracing_id={tracing_id}]" if tracing_id else "",
                delay
            )

            if attempt == max_retries:
                raise RuntimeError(
                    f"Unable to fetch '{table_name}' after {max_retries} attempts"
                ) from e

            # Dispose pool to clear any dead connections, then wait
            engine.dispose()
            time.sleep(delay)
            delay = int(delay * backoff_factor)

    # Should never reach here
    raise RuntimeError("Unexpected exit from retry loop")


class AzureSQLManager:
    """
    Azure SQL Database manager class for handling database operations.
    Provides a class-based interface for SQL operations with connection management.
    """
    
    def __init__(self, connection_string: str):
        """
        Initialize the AzureSQLManager with a connection string.
        
        Args:
            connection_string: ODBC connection string for Azure SQL Database
        """
        self.connection_string = connection_string
    
    def execute_query(self, query: str, params=None) -> bool:
        """
        Execute a SQL query with optional parameters.
        
        Args:
            query: SQL query string to execute
            params: Optional parameters for the query
            
        Returns:
            bool: True if query executed successfully, False otherwise
        """
        try:
            # Use pyodbc for direct SQL execution
            with pyodbc.connect(self.connection_string) as conn:
                cursor = conn.cursor()
                if params:
                    cursor.execute(query, params)
                else:
                    cursor.execute(query)
                conn.commit()
                return True
        except Exception as e:
            logging.error(f"Error executing SQL query: {str(e)}")
            return False
    
    def fetch_data(self, table_name: str) -> pd.DataFrame:
        """
        Fetch data from a table using the existing fetch_sql_data function.
        
        Args:
            table_name: Name of the table to fetch data from
            
        Returns:
            pd.DataFrame: Data from the table
        """
        # Set the environment variable temporarily if not set
        original_env = os.environ.get("DEEPGREEN_SQL_ODBC")
        if not original_env:
            os.environ["DEEPGREEN_SQL_ODBC"] = self.connection_string
        
        try:
            return fetch_sql_data(table_name)
        finally:
            # Restore original environment variable
            if original_env:
                os.environ["DEEPGREEN_SQL_ODBC"] = original_env
            elif "DEEPGREEN_SQL_ODBC" in os.environ:
                del os.environ["DEEPGREEN_SQL_ODBC"]
    
    def upload_data(self, data: pd.DataFrame, table_name: str, chunksize: int = 100) -> bool:
        """
        Upload data to a table using the existing upload_data_sql function.
        
        Args:
            data: DataFrame to upload
            table_name: Name of the target table
            chunksize: Number of rows to upload per batch
            
        Returns:
            bool: True if upload was successful, False otherwise
        """
        # Set the environment variable temporarily if not set
        original_env = os.environ.get("DEEPGREEN_SQL_ODBC")
        if not original_env:
            os.environ["DEEPGREEN_SQL_ODBC"] = self.connection_string
        
        try:
            upload_data_sql(data, table_name, chunksize)
            return True
        except Exception as e:
            logging.error(f"Error uploading data: {str(e)}")
            return False
        finally:
            # Restore original environment variable
            if original_env:
                os.environ["DEEPGREEN_SQL_ODBC"] = original_env
            elif "DEEPGREEN_SQL_ODBC" in os.environ:
                del os.environ["DEEPGREEN_SQL_ODBC"]


