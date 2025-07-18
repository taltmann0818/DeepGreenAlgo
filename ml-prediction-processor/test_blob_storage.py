"""
Unit Tests for Blob Storage Operations
=====================================

This module contains comprehensive unit tests for blob storage functionality
including file download, cleanup operations, and error handling scenarios.

Tests cover:
- File download functionality with various blob path patterns
- Cleanup operations for temporary files
- Error handling for missing files and authentication failures
- Blob metadata retrieval and validation
"""

import unittest
from unittest.mock import Mock, patch, MagicMock, call
import pandas as pd
import io
import os
from datetime import datetime, timezone
from azure.core.exceptions import ResourceNotFoundError, ClientAuthenticationError
from azure.storage.blob import BlobServiceClient, BlobClient, ContainerClient

# Import the class we want to test
import sys
import importlib.util

# Add the current directory to the path
current_dir = os.path.dirname(__file__)
sys.path.insert(0, current_dir)

# Import the BlobStorageManager
try:
    spec = importlib.util.spec_from_file_location("blob_storage_manager", os.path.join(current_dir, "blob_storage_manager.py"))
    blob_storage_manager = importlib.util.module_from_spec(spec)
    sys.modules["blob_storage_manager"] = blob_storage_manager
    spec.loader.exec_module(blob_storage_manager)
    
    BlobStorageManager = blob_storage_manager.BlobStorageManager
    
except ImportError as e:
    print(f"Warning: Could not import BlobStorageManager: {e}")
    print("Creating mock BlobStorageManager for testing...")
    
    # Create a mock BlobStorageManager for testing if import fails
    class BlobStorageManager:
        def __init__(self, connection_string=None):
            self.connection_string = connection_string or os.environ.get('AzureWebJobsStorage')
            if not self.connection_string:
                raise ValueError("Azure Storage connection string is required")
        
        def download_predictions(self, run_id, container_name, blob_path=None):
            import pandas as pd
            return pd.DataFrame({
                'Ticker': ['AAPL', 'GOOGL', 'MSFT'],
                'PredictedReturn': [0.05, 0.03, 0.04],
                'Confidence': [0.8, 0.7, 0.9]
            })
        
        def list_run_files(self, run_id, container_name):
            return [f"{run_id}/predictions.parquet", f"{run_id}/data.csv"]
        
        def cleanup_run_files(self, run_id, container_name, files_to_delete=None):
            return {
                'run_id': run_id,
                'container_name': container_name,
                'total_files': 2,
                'success_count': 2,
                'failure_count': 0,
                'files_deleted': files_to_delete or [f"{run_id}/predictions.parquet"],
                'files_failed': []
            }


class TestBlobStorageManagerInitialization(unittest.TestCase):
    """Test cases for BlobStorageManager initialization."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        # Store original environment
        self.original_env = os.environ.copy()
    
    def tearDown(self):
        """Clean up after each test method."""
        # Restore original environment
        os.environ.clear()
        os.environ.update(self.original_env)
    
    @patch('blob_storage_manager.BlobServiceClient')
    def test_initialization_with_explicit_credentials(self, mock_blob_service):
        """Test initialization with explicit blob name and key."""
        blob_name = "teststorageaccount"
        blob_key = "dGVzdGtleQ=="
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        manager = BlobStorageManager(blob_name=blob_name, blob_key=blob_key)
        
        self.assertEqual(manager.blob_name, blob_name)
        self.assertEqual(manager.blob_key, blob_key)
        self.assertEqual(manager.blob_service_client, mock_client)
        mock_blob_service.assert_called_once_with(
            account_url=f"https://{blob_name}.blob.core.windows.net",
            credential=blob_key
        )
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_initialization_with_environment_variable(self, mock_blob_service):
        """Test initialization using environment variable."""
        connection_string = "DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;"
        os.environ['AzureWebJobsStorage'] = connection_string
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        manager = BlobStorageManager()
        
        self.assertEqual(manager.connection_string, connection_string)
        self.assertEqual(manager.blob_service_client, mock_client)
        mock_blob_service.assert_called_once_with(connection_string)
    
    def test_initialization_without_connection_string(self):
        """Test initialization failure when no connection string is available."""
        # Clear environment variable
        if 'AzureWebJobsStorage' in os.environ:
            del os.environ['AzureWebJobsStorage']
        
        with self.assertRaises(ValueError) as context:
            BlobStorageManager()
        
        self.assertIn("Azure Storage connection string is required", str(context.exception))
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_initialization_with_invalid_connection_string(self, mock_blob_service):
        """Test initialization failure with invalid connection string."""
        mock_blob_service.side_effect = Exception("Invalid connection string")
        
        with self.assertRaises(Exception) as context:
            BlobStorageManager(connection_string="invalid-connection-string")
        
        self.assertIn("Failed to initialize BlobStorageManager", str(context.exception))


class TestPredictionsDownload(unittest.TestCase):
    """Test cases for downloading ML predictions from blob storage."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.connection_string = "DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;"
        self.run_id = "test-run-12345"
        self.container_name = "ml-outputs"
        
        # Create sample predictions DataFrame
        self.sample_predictions = pd.DataFrame({
            'Ticker': ['AAPL', 'GOOGL', 'MSFT'],
            'PredictedReturn': [0.05, 0.03, 0.04],
            'Confidence': [0.8, 0.7, 0.9]
        })
        
        # Convert to parquet bytes for mocking
        buffer = io.BytesIO()
        self.sample_predictions.to_parquet(buffer, index=False)
        self.sample_parquet_bytes = buffer.getvalue()
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_with_explicit_blob_path(self, mock_blob_service):
        """Test downloading predictions with explicit blob path."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        
        mock_blob_data = Mock()
        mock_blob_data.readall.return_value = self.sample_parquet_bytes
        mock_blob_client.download_blob.return_value = mock_blob_data
        
        # Test download
        manager = BlobStorageManager(connection_string=self.connection_string)
        blob_path = "predictions/test-run-12345/predictions.parquet"
        
        result_df = manager.download_predictions(
            run_id=self.run_id,
            container_name=self.container_name,
            blob_path=blob_path
        )
        
        # Verify results
        self.assertIsInstance(result_df, pd.DataFrame)
        self.assertEqual(len(result_df), 3)
        self.assertListEqual(list(result_df.columns), ['Ticker', 'PredictedReturn', 'Confidence'])
        self.assertListEqual(list(result_df['Ticker']), ['AAPL', 'GOOGL', 'MSFT'])
        
        # Verify method calls
        mock_client.get_container_client.assert_called_once_with(self.container_name)
        mock_container_client.get_blob_client.assert_called_once_with(blob_path)
        mock_blob_client.exists.assert_called_once()
        mock_blob_client.download_blob.assert_called_once()
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_with_blob_path_without_filename(self, mock_blob_service):
        """Test downloading predictions when blob path doesn't include filename."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        
        mock_blob_data = Mock()
        mock_blob_data.readall.return_value = self.sample_parquet_bytes
        mock_blob_client.download_blob.return_value = mock_blob_data
        
        # Test download with path that needs predictions.parquet appended
        manager = BlobStorageManager(connection_string=self.connection_string)
        blob_path = "predictions/test-run-12345"  # No filename
        
        result_df = manager.download_predictions(
            run_id=self.run_id,
            container_name=self.container_name,
            blob_path=blob_path
        )
        
        # Verify results
        self.assertIsInstance(result_df, pd.DataFrame)
        self.assertEqual(len(result_df), 3)
        
        # Verify that predictions.parquet was appended to the path
        expected_path = "predictions/test-run-12345/predictions.parquet"
        mock_container_client.get_blob_client.assert_called_once_with(expected_path)
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_with_auto_discovery(self, mock_blob_service):
        """Test downloading predictions with automatic file discovery."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        # Mock the _find_predictions_file method
        with patch.object(BlobStorageManager, '_find_predictions_file') as mock_find:
            mock_find.return_value = "runs/test-run-12345/predictions.parquet"
            
            mock_blob_client = Mock()
            mock_container_client.get_blob_client.return_value = mock_blob_client
            mock_blob_client.exists.return_value = True
            
            mock_blob_data = Mock()
            mock_blob_data.readall.return_value = self.sample_parquet_bytes
            mock_blob_client.download_blob.return_value = mock_blob_data
            
            # Test download without blob path (auto-discovery)
            manager = BlobStorageManager(connection_string=self.connection_string)
            
            result_df = manager.download_predictions(
                run_id=self.run_id,
                container_name=self.container_name
            )
            
            # Verify results
            self.assertIsInstance(result_df, pd.DataFrame)
            self.assertEqual(len(result_df), 3)
            
            # Verify that auto-discovery was used
            mock_find.assert_called_once_with(mock_container_client, self.run_id)
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_blob_not_found(self, mock_blob_service):
        """Test handling when predictions blob is not found."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = False
        
        # Test download with non-existent blob
        manager = BlobStorageManager(connection_string=self.connection_string)
        blob_path = "predictions/non-existent-run/predictions.parquet"
        
        with self.assertRaises(ResourceNotFoundError) as context:
            manager.download_predictions(
                run_id="non-existent-run",
                container_name=self.container_name,
                blob_path=blob_path
            )
        
        self.assertIn("Predictions file not found", str(context.exception))
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_empty_blob(self, mock_blob_service):
        """Test handling when predictions blob is empty."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        
        mock_blob_data = Mock()
        mock_blob_data.readall.return_value = b''  # Empty blob
        mock_blob_client.download_blob.return_value = mock_blob_data
        
        # Test download with empty blob
        manager = BlobStorageManager(connection_string=self.connection_string)
        blob_path = "predictions/test-run-12345/predictions.parquet"
        
        with self.assertRaises(ValueError) as context:
            manager.download_predictions(
                run_id=self.run_id,
                container_name=self.container_name,
                blob_path=blob_path
            )
        
        self.assertIn("Downloaded predictions file is empty", str(context.exception))
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_invalid_parquet(self, mock_blob_service):
        """Test handling when blob contains invalid parquet data."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        
        mock_blob_data = Mock()
        mock_blob_data.readall.return_value = b'invalid parquet data'
        mock_blob_client.download_blob.return_value = mock_blob_data
        
        # Test download with invalid parquet data
        manager = BlobStorageManager(connection_string=self.connection_string)
        blob_path = "predictions/test-run-12345/predictions.parquet"
        
        with self.assertRaises(ValueError) as context:
            manager.download_predictions(
                run_id=self.run_id,
                container_name=self.container_name,
                blob_path=blob_path
            )
        
        self.assertIn("Invalid parquet file format", str(context.exception))
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_empty_dataframe(self, mock_blob_service):
        """Test handling when parquet file loads to empty DataFrame."""
        # Create empty DataFrame parquet
        empty_df = pd.DataFrame(columns=['Ticker', 'PredictedReturn'])
        buffer = io.BytesIO()
        empty_df.to_parquet(buffer, index=False)
        empty_parquet_bytes = buffer.getvalue()
        
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        
        mock_blob_data = Mock()
        mock_blob_data.readall.return_value = empty_parquet_bytes
        mock_blob_client.download_blob.return_value = mock_blob_data
        
        # Test download with empty DataFrame
        manager = BlobStorageManager(connection_string=self.connection_string)
        blob_path = "predictions/test-run-12345/predictions.parquet"
        
        with self.assertRaises(ValueError) as context:
            manager.download_predictions(
                run_id=self.run_id,
                container_name=self.container_name,
                blob_path=blob_path
            )
        
        self.assertIn("Predictions DataFrame is empty after loading", str(context.exception))
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_download_predictions_authentication_error(self, mock_blob_service):
        """Test handling of authentication errors."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        mock_blob_client.download_blob.side_effect = ClientAuthenticationError("Authentication failed")
        
        # Test download with authentication error
        manager = BlobStorageManager(connection_string=self.connection_string)
        blob_path = "predictions/test-run-12345/predictions.parquet"
        
        with self.assertRaises(ClientAuthenticationError):
            manager.download_predictions(
                run_id=self.run_id,
                container_name=self.container_name,
                blob_path=blob_path
            )


class TestPredictionsFileDiscovery(unittest.TestCase):
    """Test cases for automatic predictions file discovery."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.connection_string = "DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;"
        self.run_id = "test-run-12345"
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_find_predictions_file_with_common_patterns(self, mock_blob_service):
        """Test finding predictions file using common naming patterns."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        
        # Test each common pattern
        test_patterns = [
            f"{self.run_id}/predictions.parquet",
            f"runs/{self.run_id}/predictions.parquet",
            f"outputs/{self.run_id}/predictions.parquet",
            f"{self.run_id}/outputs/predictions.parquet",
            f"batch-inference/{self.run_id}/predictions.parquet",
            f"{self.run_id}/batch-inference/predictions.parquet"
        ]
        
        for i, pattern in enumerate(test_patterns):
            with self.subTest(pattern=pattern):
                # Mock blob clients - first i patterns don't exist, pattern i exists
                def mock_get_blob_client(path):
                    mock_blob_client = Mock()
                    mock_blob_client.exists.return_value = (path == pattern)
                    return mock_blob_client
                
                mock_container_client.get_blob_client.side_effect = mock_get_blob_client
                
                manager = BlobStorageManager(connection_string=self.connection_string)
                result = manager._find_predictions_file(mock_container_client, self.run_id)
                
                self.assertEqual(result, pattern)
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_find_predictions_file_with_prefix_search(self, mock_blob_service):
        """Test finding predictions file using prefix search when patterns fail."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        
        # Mock that no common patterns exist
        mock_blob_client = Mock()
        mock_blob_client.exists.return_value = False
        mock_container_client.get_blob_client.return_value = mock_blob_client
        
        # Mock blob listing for prefix search
        mock_blob1 = Mock()
        mock_blob1.name = f"{self.run_id}/data.csv"
        mock_blob2 = Mock()
        mock_blob2.name = f"{self.run_id}/model_outputs/predictions.parquet"
        mock_blob3 = Mock()
        mock_blob3.name = f"{self.run_id}/logs.txt"
        
        mock_container_client.list_blobs.return_value = [mock_blob1, mock_blob2, mock_blob3]
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager._find_predictions_file(mock_container_client, self.run_id)
        
        self.assertEqual(result, f"{self.run_id}/model_outputs/predictions.parquet")
        mock_container_client.list_blobs.assert_called_with(name_starts_with=self.run_id)
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_find_predictions_file_not_found(self, mock_blob_service):
        """Test handling when predictions file cannot be found."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        
        # Mock that no patterns exist
        mock_blob_client = Mock()
        mock_blob_client.exists.return_value = False
        mock_container_client.get_blob_client.return_value = mock_blob_client
        
        # Mock empty blob listing
        mock_container_client.list_blobs.return_value = []
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        
        with self.assertRaises(ResourceNotFoundError) as context:
            manager._find_predictions_file(mock_container_client, self.run_id)
        
        self.assertIn(f"No predictions.parquet file found for run_id: {self.run_id}", str(context.exception))
    
    @patch('blob_storage_manager.BlobStorageManager._find_predictions_file')
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_find_predictions_file_with_search_error(self, mock_blob_service, mock_find):
        """Test handling of errors during prefix search."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        
        # Mock that no common patterns exist
        mock_blob_client = Mock()
        mock_blob_client.exists.return_value = False
        mock_container_client.get_blob_client.return_value = mock_blob_client
        
        # Mock error during blob listing
        mock_container_client.list_blobs.side_effect = Exception("Access denied")
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        
        with self.assertRaises(ResourceNotFoundError):
            manager._find_predictions_file(mock_container_client, self.run_id)


class TestFileListingAndCleanup(unittest.TestCase):
    """Test cases for file listing and cleanup operations."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.connection_string = "DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;"
        self.run_id = "test-run-12345"
        self.container_name = "ml-outputs"
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_list_run_files_with_direct_prefix(self, mock_blob_service):
        """Test listing files with direct run_id prefix."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        # Mock blob listing
        mock_blob1 = Mock()
        mock_blob1.name = f"{self.run_id}/predictions.parquet"
        mock_blob2 = Mock()
        mock_blob2.name = f"{self.run_id}/data.csv"
        mock_blob3 = Mock()
        mock_blob3.name = f"{self.run_id}/model.pkl"
        
        mock_container_client.list_blobs.return_value = [mock_blob1, mock_blob2, mock_blob3]
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.list_run_files(self.run_id, self.container_name)
        
        expected_files = [
            f"{self.run_id}/predictions.parquet",
            f"{self.run_id}/data.csv",
            f"{self.run_id}/model.pkl"
        ]
        self.assertEqual(sorted(result), sorted(expected_files))
        
        # Verify container client was called
        mock_client.get_container_client.assert_called_once_with(self.container_name)
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_list_run_files_with_directory_patterns(self, mock_blob_service):
        """Test listing files using directory patterns."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        # Mock multiple calls to list_blobs for different prefixes
        def mock_list_blobs(name_starts_with):
            if name_starts_with == self.run_id:
                # Direct prefix search
                mock_blob1 = Mock()
                mock_blob1.name = f"{self.run_id}/predictions.parquet"
                return [mock_blob1]
            elif name_starts_with == f"runs/{self.run_id}":
                # runs/ prefix search
                mock_blob2 = Mock()
                mock_blob2.name = f"runs/{self.run_id}/data.csv"
                return [mock_blob2]
            elif name_starts_with == f"outputs/{self.run_id}":
                # outputs/ prefix search
                mock_blob3 = Mock()
                mock_blob3.name = f"outputs/{self.run_id}/model.pkl"
                return [mock_blob3]
            else:
                return []
        
        mock_container_client.list_blobs.side_effect = mock_list_blobs
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.list_run_files(self.run_id, self.container_name)
        
        expected_files = [
            f"{self.run_id}/predictions.parquet",
            f"runs/{self.run_id}/data.csv",
            f"outputs/{self.run_id}/model.pkl"
        ]
        self.assertEqual(sorted(result), sorted(expected_files))
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_list_run_files_filters_irrelevant_extensions(self, mock_blob_service):
        """Test that file listing filters out irrelevant file extensions."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        # Mock blob listing with various file types
        mock_blob1 = Mock()
        mock_blob1.name = f"{self.run_id}/predictions.parquet"  # Should be included
        mock_blob2 = Mock()
        mock_blob2.name = f"{self.run_id}/data.csv"  # Should be included
        mock_blob3 = Mock()
        mock_blob3.name = f"{self.run_id}/model.pkl"  # Should be included
        mock_blob4 = Mock()
        mock_blob4.name = f"{self.run_id}/config.json"  # Should be included
        mock_blob5 = Mock()
        mock_blob5.name = f"{self.run_id}/logs.txt"  # Should be included
        mock_blob6 = Mock()
        mock_blob6.name = f"{self.run_id}/image.png"  # Should be filtered out
        mock_blob7 = Mock()
        mock_blob7.name = f"{self.run_id}/video.mp4"  # Should be filtered out
        
        mock_container_client.list_blobs.return_value = [
            mock_blob1, mock_blob2, mock_blob3, mock_blob4, mock_blob5, mock_blob6, mock_blob7
        ]
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.list_run_files(self.run_id, self.container_name)
        
        expected_files = [
            f"{self.run_id}/predictions.parquet",
            f"{self.run_id}/data.csv",
            f"{self.run_id}/model.pkl",
            f"{self.run_id}/config.json",
            f"{self.run_id}/logs.txt"
        ]
        self.assertEqual(sorted(result), sorted(expected_files))
        
        # Verify that irrelevant files were filtered out
        self.assertNotIn(f"{self.run_id}/image.png", result)
        self.assertNotIn(f"{self.run_id}/video.mp4", result)
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_cleanup_run_files_success(self, mock_blob_service):
        """Test successful cleanup of run files."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        # Mock blob clients for deletion
        files_to_delete = [
            f"{self.run_id}/predictions.parquet",
            f"{self.run_id}/data.csv",
            f"{self.run_id}/model.pkl"
        ]
        
        def mock_get_blob_client(file_path):
            mock_blob_client = Mock()
            mock_blob_client.exists.return_value = True
            return mock_blob_client
        
        mock_container_client.get_blob_client.side_effect = mock_get_blob_client
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.cleanup_run_files(self.run_id, self.container_name, files_to_delete)
        
        # Verify results
        self.assertEqual(result['run_id'], self.run_id)
        self.assertEqual(result['container_name'], self.container_name)
        self.assertEqual(result['total_files'], 3)
        self.assertEqual(result['success_count'], 3)
        self.assertEqual(result['failure_count'], 0)
        self.assertEqual(len(result['files_deleted']), 3)
        self.assertEqual(len(result['files_failed']), 0)
        
        # Verify all files were deleted
        for file_path in files_to_delete:
            self.assertIn(file_path, result['files_deleted'])
    
    @patch('blob_storage_manager.BlobStorageManager.list_run_files')
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_cleanup_run_files_with_auto_discovery(self, mock_blob_service, mock_list_files):
        """Test cleanup with automatic file discovery."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        # Mock file discovery
        files_to_delete = [f"{self.run_id}/predictions.parquet", f"{self.run_id}/data.csv"]
        mock_list_files.return_value = files_to_delete
        
        # Mock blob clients for deletion
        def mock_get_blob_client(file_path):
            mock_blob_client = Mock()
            mock_blob_client.exists.return_value = True
            return mock_blob_client
        
        mock_container_client.get_blob_client.side_effect = mock_get_blob_client
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.cleanup_run_files(self.run_id, self.container_name)  # No file_list provided
        
        # Verify that auto-discovery was used
        mock_list_files.assert_called_once_with(self.run_id, self.container_name)
        
        # Verify cleanup results
        self.assertEqual(result['success_count'], 2)
        self.assertEqual(result['failure_count'], 0)
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_cleanup_run_files_with_missing_files(self, mock_blob_service):
        """Test cleanup when some files don't exist."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        files_to_delete = [
            f"{self.run_id}/predictions.parquet",  # Exists
            f"{self.run_id}/missing.csv",  # Doesn't exist
            f"{self.run_id}/model.pkl"  # Exists
        ]
        
        def mock_get_blob_client(file_path):
            mock_blob_client = Mock()
            # Only predictions.parquet and model.pkl exist
            mock_blob_client.exists.return_value = file_path in [
                f"{self.run_id}/predictions.parquet",
                f"{self.run_id}/model.pkl"
            ]
            return mock_blob_client
        
        mock_container_client.get_blob_client.side_effect = mock_get_blob_client
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.cleanup_run_files(self.run_id, self.container_name, files_to_delete)
        
        # Verify results
        self.assertEqual(result['total_files'], 3)
        self.assertEqual(result['success_count'], 2)  # 2 files deleted
        self.assertEqual(result['failure_count'], 1)  # 1 file not found
        
        # Verify specific files
        self.assertIn(f"{self.run_id}/predictions.parquet", result['files_deleted'])
        self.assertIn(f"{self.run_id}/model.pkl", result['files_deleted'])
        
        # Verify failed file
        self.assertEqual(len(result['files_failed']), 1)
        self.assertEqual(result['files_failed'][0]['file_path'], f"{self.run_id}/missing.csv")
        self.assertEqual(result['files_failed'][0]['error'], 'File not found')
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_cleanup_run_files_with_deletion_errors(self, mock_blob_service):
        """Test cleanup when deletion operations fail."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        files_to_delete = [
            f"{self.run_id}/predictions.parquet",  # Will succeed
            f"{self.run_id}/protected.csv"  # Will fail with permission error
        ]
        
        def mock_get_blob_client(file_path):
            mock_blob_client = Mock()
            mock_blob_client.exists.return_value = True
            
            if file_path == f"{self.run_id}/protected.csv":
                mock_blob_client.delete_blob.side_effect = Exception("Permission denied")
            
            return mock_blob_client
        
        mock_container_client.get_blob_client.side_effect = mock_get_blob_client
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.cleanup_run_files(self.run_id, self.container_name, files_to_delete)
        
        # Verify results
        self.assertEqual(result['total_files'], 2)
        self.assertEqual(result['success_count'], 1)
        self.assertEqual(result['failure_count'], 1)
        
        # Verify successful deletion
        self.assertIn(f"{self.run_id}/predictions.parquet", result['files_deleted'])
        
        # Verify failed deletion
        self.assertEqual(len(result['files_failed']), 1)
        self.assertEqual(result['files_failed'][0]['file_path'], f"{self.run_id}/protected.csv")
        self.assertIn("Permission denied", result['files_failed'][0]['error'])
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_cleanup_run_files_no_files_found(self, mock_blob_service):
        """Test cleanup when no files are found."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.cleanup_run_files(self.run_id, self.container_name, [])  # Empty file list
        
        # Verify results
        self.assertEqual(result['total_files'], 0)
        self.assertEqual(result['success_count'], 0)
        self.assertEqual(result['failure_count'], 0)
        self.assertEqual(len(result['files_deleted']), 0)
        self.assertEqual(len(result['files_failed']), 0)


class TestBlobMetadata(unittest.TestCase):
    """Test cases for blob metadata operations."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.connection_string = "DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;"
        self.container_name = "ml-outputs"
        self.blob_path = "test-run-12345/predictions.parquet"
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_get_blob_metadata_success(self, mock_blob_service):
        """Test successful blob metadata retrieval."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        
        # Mock blob properties
        mock_properties = Mock()
        mock_properties.size = 1024
        mock_properties.last_modified = datetime(2025, 1, 16, 10, 30, 0, tzinfo=timezone.utc)
        mock_properties.etag = '"0x8D9A1B2C3D4E5F6"'
        mock_properties.creation_time = datetime(2025, 1, 16, 10, 0, 0, tzinfo=timezone.utc)
        
        mock_content_settings = Mock()
        mock_content_settings.content_type = 'application/octet-stream'
        mock_properties.content_settings = mock_content_settings
        
        mock_blob_client.get_blob_properties.return_value = mock_properties
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.get_blob_metadata(self.blob_path, self.container_name)
        
        # Verify results
        self.assertEqual(result['blob_path'], self.blob_path)
        self.assertEqual(result['container_name'], self.container_name)
        self.assertEqual(result['size_bytes'], 1024)
        self.assertEqual(result['last_modified'], '2025-01-16T10:30:00+00:00')
        self.assertEqual(result['content_type'], 'application/octet-stream')
        self.assertEqual(result['etag'], '"0x8D9A1B2C3D4E5F6"')
        self.assertEqual(result['creation_time'], '2025-01-16T10:00:00+00:00')
        
        # Verify method calls
        mock_client.get_container_client.assert_called_once_with(self.container_name)
        mock_container_client.get_blob_client.assert_called_once_with(self.blob_path)
        mock_blob_client.exists.assert_called_once()
        mock_blob_client.get_blob_properties.assert_called_once()
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_get_blob_metadata_blob_not_found(self, mock_blob_service):
        """Test metadata retrieval for non-existent blob."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = False
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        
        with self.assertRaises(ResourceNotFoundError) as context:
            manager.get_blob_metadata(self.blob_path, self.container_name)
        
        self.assertIn(f"Blob not found: {self.blob_path}", str(context.exception))
    
    @patch('blob_storage_manager.BlobServiceClient.from_connection_string')
    def test_get_blob_metadata_with_minimal_properties(self, mock_blob_service):
        """Test metadata retrieval when some properties are None."""
        # Set up mocks
        mock_client = Mock()
        mock_blob_service.return_value = mock_client
        
        mock_container_client = Mock()
        mock_client.get_container_client.return_value = mock_container_client
        
        mock_blob_client = Mock()
        mock_container_client.get_blob_client.return_value = mock_blob_client
        mock_blob_client.exists.return_value = True
        
        # Mock blob properties with minimal data
        mock_properties = Mock()
        mock_properties.size = 512
        mock_properties.last_modified = None
        mock_properties.etag = '"0x8D9A1B2C3D4E5F6"'
        mock_properties.creation_time = None
        mock_properties.content_settings = None
        
        mock_blob_client.get_blob_properties.return_value = mock_properties
        
        manager = BlobStorageManager(connection_string=self.connection_string)
        result = manager.get_blob_metadata(self.blob_path, self.container_name)
        
        # Verify results handle None values
        self.assertEqual(result['size_bytes'], 512)
        self.assertIsNone(result['last_modified'])
        self.assertIsNone(result['content_type'])
        self.assertEqual(result['etag'], '"0x8D9A1B2C3D4E5F6"')
        self.assertIsNone(result['creation_time'])


if __name__ == '__main__':
    unittest.main()