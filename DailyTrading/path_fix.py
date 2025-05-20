"""
This module modifies sys.path to ensure that torch and other dependencies can be found.
It should be imported at the beginning of the function code.
"""
import sys
import os
import logging

def fix_path():
    """
    Add potential torch installation locations to sys.path
    """
    logging.info("Fixing Python path for torch...")
    
    # Log current sys.path
    logging.info(f"Current sys.path: {sys.path}")
    
    # Add potential torch installation locations
    potential_paths = [
        '/home/site/wwwroot/.python_packages/lib/site-packages',
        '/home/site/wwwroot/.python_packages/lib/python3.11/site-packages',
        '/usr/local/lib/python3.11/site-packages',
        os.path.join(os.path.dirname(os.path.dirname(__file__)), '.python_packages/lib/site-packages')
    ]
    
    for path in potential_paths:
        if path not in sys.path and os.path.exists(path):
            logging.info(f"Adding {path} to sys.path")
            sys.path.insert(0, path)
    
    # Log updated sys.path
    logging.info(f"Updated sys.path: {sys.path}")
    
    # Try to import torch to verify
    try:
        import torch
        logging.info(f"Successfully imported torch {torch.__version__}")
        return True
    except ImportError as e:
        logging.error(f"Failed to import torch: {str(e)}")
        return False