FROM mcr.microsoft.com/azure-functions/python:4-python3.11

ENV AzureWebJobsScriptRoot=/home/site/wwwroot \
    AzureFunctionsJobHost__Logging__Console__IsEnabled=true

WORKDIR /home/site/wwwroot

COPY requirements.txt startup.sh ./

# Make startup script executable
RUN chmod +x startup.sh

# Install PyTorch separately to ensure it's properly installed
RUN pip install --no-cache-dir torch==2.0.1 torchvision==0.15.2
# Verify PyTorch installation
RUN python -c "import torch; print(f'PyTorch version: {torch.__version__}')"

# Install the rest of the requirements
RUN pip install --no-cache-dir -r requirements.txt

COPY . .

# Set the startup command to run our custom script first
CMD ["/bin/bash", "-c", "./startup.sh && /azure-functions-host/Microsoft.Azure.WebJobs.Script.WebHost"]
