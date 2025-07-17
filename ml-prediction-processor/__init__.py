import azure.functions as func
import logging
import json
import os
import traceback
from datetime import datetime
from typing import Dict, Any, Optional

# Configure logging
logging.basicConfig(level=logging.INFO)
logger = logging.getLogger(__name__)


def main(eventGridEvent: func.EventGridEvent) -> func.HttpResponse:
    """
    Main entry point for EventGrid-triggered ML Prediction Trading Function
    
    This function processes Azure ML Batch endpoint completion events and executes
    the full trading pipeline: prediction processing -> alpha generation -> 
    portfolio optimization -> trade execution -> audit logging -> cleanup
    
    Args:
        eventGridEvent: EventGrid event containing ML run completion data
        
    Returns:
        HTTP response indicating success/failure for EventGrid retry logic
    """
    start_time = datetime.utcnow()
    correlation_id = eventGridEvent.id
    
    # Set up structured logging context
    logger.info(f"[{correlation_id}] ML Prediction Trading Function started", extra={
        'correlation_id': correlation_id,
        'event_type': eventGridEvent.event_type,
        'event_time': eventGridEvent.event_time,
        'subject': eventGridEvent.subject
    })
    
    try:
        # Validate environment variables
        _validate_environment()
        
        # Validate EventGrid event
        event_data = _validate_event(eventGridEvent)
        if not event_data:
            return func.HttpResponse(
                "Invalid event data",
                status_code=400
            )
        
        run_id = event_data.get('runId')
        logger.info(f"[{correlation_id}] Processing ML run: {run_id}")
        
        # TODO: Implement the full pipeline
        # 1. Download predictions from blob storage
        # 2. Process through alpha pipeline
        # 3. Execute trades via portfolio manager
        # 4. Log to Azure SQL
        # 5. Cleanup blob storage
        
        # Placeholder response for now
        execution_time = (datetime.utcnow() - start_time).total_seconds()
        logger.info(f"[{correlation_id}] Function completed successfully in {execution_time:.2f}s")
        
        return func.HttpResponse(
            json.dumps({
                "status": "success",
                "correlation_id": correlation_id,
                "run_id": run_id,
                "execution_time_seconds": execution_time
            }),
            status_code=200,
            mimetype="application/json"
        )
        
    except Exception as e:
        execution_time = (datetime.utcnow() - start_time).total_seconds()
        error_msg = f"Function failed: {str(e)}"
        
        logger.error(f"[{correlation_id}] {error_msg}", extra={
            'correlation_id': correlation_id,
            'error': str(e),
            'traceback': traceback.format_exc(),
            'execution_time_seconds': execution_time
        })
        
        # Return appropriate HTTP status for EventGrid retry logic
        if isinstance(e, ValueError):
            # Client error - don't retry
            return func.HttpResponse(error_msg, status_code=400)
        else:
            # Server error - EventGrid will retry
            return func.HttpResponse(error_msg, status_code=500)


def _validate_environment() -> None:
    """Validate required environment variables are present"""
    required_vars = [
        'AZURE_STORAGE_CONNECTION_STRING',
        'DEEPGREEN_SQL_ODBC',
        'POLYGON_API_KEY',
        'ALPACA_API_KEY',
        'ALPACA_API_SECRET'
    ]
    
    missing_vars = [var for var in required_vars if not os.environ.get(var)]
    if missing_vars:
        raise ValueError(f"Missing required environment variables: {missing_vars}")


def _validate_event(event: func.EventGridEvent) -> Optional[Dict[str, Any]]:
    """
    Validate EventGrid event schema and extract required data
    
    Args:
        event: EventGrid event from Azure ML
        
    Returns:
        Dict containing validated event data or None if invalid
    """
    try:
        # Check event type
        if event.event_type != "Microsoft.MachineLearningServices.RunCompleted":
            logger.warning(f"Unexpected event type: {event.event_type}")
            return None
        
        # Parse event data
        event_data = event.get_json()
        
        # Validate required fields
        required_fields = ['runId', 'runStatus']
        for field in required_fields:
            if field not in event_data:
                logger.error(f"Missing required field in event data: {field}")
                return None
        
        # Check run status
        if event_data.get('runStatus') != 'Completed':
            logger.info(f"Run not completed, status: {event_data.get('runStatus')}")
            return None
        
        return event_data
        
    except Exception as e:
        logger.error(f"Error validating event: {str(e)}")
        return None