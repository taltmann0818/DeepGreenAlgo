#!/bin/bash

# Log startup
echo "Running custom startup script..."

# Check if torch is installed
if ! python -c "import torch" &> /dev/null; then
    echo "PyTorch not found, installing..."
    pip install torch==2.0.1 torchvision==0.15.2
    
    # Verify installation
    if python -c "import torch; print(f'PyTorch version: {torch.__version__}')" &> /dev/null; then
        echo "PyTorch installed successfully"
    else
        echo "Failed to install PyTorch"
        exit 1
    fi
else
    echo "PyTorch already installed"
fi

# Continue with normal startup
echo "Custom startup completed, continuing with normal startup..."