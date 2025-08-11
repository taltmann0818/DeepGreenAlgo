"""
Rate limiting module for yfinance API calls.

This module provides rate limiting capabilities using token bucket algorithm
to respect yfinance API limits and prevent rate limit violations.
"""

import time
import threading
from collections import deque
from dataclasses import dataclass
from typing import Optional
import logging


@dataclass
class RateLimitStatus:
    """Status information for rate limiting."""
    endpoint: str
    requests_remaining: int
    reset_time: float
    current_rate: float
    throttle_active: bool


class TokenBucket:
    """
    Token bucket implementation for rate limiting.
    
    This class implements a token bucket algorithm that allows burst requests
    up to a certain limit while maintaining an average rate over time.
    """
    
    def __init__(self, rate: float, burst_limit: int):
        """
        Initialize token bucket.
        
        Args:
            rate: Tokens per second (requests per second)
            burst_limit: Maximum tokens in bucket (burst capacity)
        """
        self.rate = rate
        self.burst_limit = burst_limit
        self.tokens = burst_limit
        self.last_update = time.time()
        self.lock = threading.Lock()
    
    def consume(self, tokens: int = 1) -> bool:
        """
        Try to consume tokens from the bucket.
        
        Args:
            tokens: Number of tokens to consume
            
        Returns:
            True if tokens were consumed, False if not enough tokens available
        """
        with self.lock:
            now = time.time()
            # Add tokens based on elapsed time
            elapsed = now - self.last_update
            self.tokens = min(self.burst_limit, self.tokens + elapsed * self.rate)
            self.last_update = now
            
            if self.tokens >= tokens:
                self.tokens -= tokens
                return True
            return False
    
    def wait_time(self, tokens: int = 1) -> float:
        """
        Calculate wait time needed to consume tokens.
        
        Args:
            tokens: Number of tokens needed
            
        Returns:
            Wait time in seconds
        """
        with self.lock:
            now = time.time()
            elapsed = now - self.last_update
            current_tokens = min(self.burst_limit, self.tokens + elapsed * self.rate)
            
            if current_tokens >= tokens:
                return 0.0
            
            needed_tokens = tokens - current_tokens
            return needed_tokens / self.rate


class RateLimiter:
    """
    Rate limiter with adaptive throttling for yfinance API calls.
    
    This class provides rate limiting with the following features:
    - Token bucket algorithm for burst handling
    - Adaptive throttling based on response times
    - Request history tracking
    - Multiple endpoint support
    """
    
    def __init__(self, 
                 requests_per_minute: int = 20,
                 burst_limit: int = 10,
                 adaptive_throttling: bool = True):
        """
        Initialize rate limiter.
        
        Args:
            requests_per_minute: Maximum requests per minute
            burst_limit: Maximum burst requests
            adaptive_throttling: Enable adaptive throttling based on response times
        """
        self.requests_per_minute = requests_per_minute
        self.burst_limit = burst_limit
        self.adaptive_throttling = adaptive_throttling
        
        # Convert to requests per second for token bucket
        requests_per_second = requests_per_minute / 60.0
        self.token_bucket = TokenBucket(requests_per_second, burst_limit)
        
        # Request history for adaptive throttling
        self.request_history = deque(maxlen=100)
        self.response_times = deque(maxlen=50)
        
        # Adaptive throttling parameters
        self.base_delay = 0.1  # Base delay between requests
        self.max_delay = 5.0   # Maximum delay
        self.throttle_threshold = 2.0  # Response time threshold for throttling
        
        self.logger = logging.getLogger(__name__)
        
        self.logger.info(f"Initialized RateLimiter: {requests_per_minute} req/min, "
                        f"burst: {burst_limit}, adaptive: {adaptive_throttling}")
    
    def acquire(self, tokens: int = 1) -> float:
        """
        Acquire permission to make API request.
        
        Args:
            tokens: Number of tokens to acquire
            
        Returns:
            Actual delay time in seconds
        """
        start_time = time.time()
        
        # Check token bucket
        if not self.token_bucket.consume(tokens):
            wait_time = self.token_bucket.wait_time(tokens)
            if wait_time > 0:
                self.logger.debug(f"Rate limit: waiting {wait_time:.2f}s for {tokens} tokens")
                time.sleep(wait_time)
                # Try again after waiting
                self.token_bucket.consume(tokens)
        
        # Apply adaptive throttling
        adaptive_delay = self._calculate_adaptive_delay()
        if adaptive_delay > 0:
            self.logger.debug(f"Adaptive throttling: additional {adaptive_delay:.2f}s delay")
            time.sleep(adaptive_delay)
        
        # Record request time
        self.request_history.append(time.time())
        
        total_delay = time.time() - start_time
        return total_delay
    
    def record_response(self, response_time: float, status_code: int = 200):
        """
        Record API response for adaptive throttling.
        
        Args:
            response_time: Response time in seconds
            status_code: HTTP status code
        """
        self.response_times.append(response_time)
        
        if status_code == 429:  # Too Many Requests
            self.logger.warning("Rate limit exceeded (429), increasing throttling")
            # Add penalty delay for rate limit violations
            time.sleep(min(5.0, response_time * 2))
        elif status_code >= 500:  # Server errors
            self.logger.warning(f"Server error ({status_code}), applying backoff")
            time.sleep(min(2.0, response_time))
    
    def _calculate_adaptive_delay(self) -> float:
        """
        Calculate adaptive delay based on recent response times.
        
        Returns:
            Additional delay in seconds
        """
        if not self.adaptive_throttling or len(self.response_times) < 5:
            return self.base_delay
        
        # Calculate average response time
        avg_response_time = sum(self.response_times) / len(self.response_times)
        
        if avg_response_time > self.throttle_threshold:
            # Increase delay based on response time
            multiplier = min(3.0, avg_response_time / self.throttle_threshold)
            adaptive_delay = self.base_delay * multiplier
            return min(self.max_delay, adaptive_delay)
        
        return self.base_delay
    
    def get_status(self) -> RateLimitStatus:
        """
        Get current rate limit status.
        
        Returns:
            RateLimitStatus object with current status
        """
        with self.token_bucket.lock:
            now = time.time()
            elapsed = now - self.token_bucket.last_update
            current_tokens = min(
                self.token_bucket.burst_limit,
                self.token_bucket.tokens + elapsed * self.token_bucket.rate
            )
            
            # Calculate current rate from request history
            recent_requests = [t for t in self.request_history if now - t < 60]
            current_rate = len(recent_requests)
            
            # Check if throttling is active
            throttle_active = len(self.response_times) > 0 and \
                            sum(self.response_times) / len(self.response_times) > self.throttle_threshold
            
            return RateLimitStatus(
                endpoint="yfinance",
                requests_remaining=int(current_tokens),
                reset_time=now + (self.token_bucket.burst_limit - current_tokens) / self.token_bucket.rate,
                current_rate=current_rate,
                throttle_active=throttle_active
            )
    
    def reset(self):
        """Reset rate limiter state."""
        with self.token_bucket.lock:
            self.token_bucket.tokens = self.token_bucket.burst_limit
            self.token_bucket.last_update = time.time()
        
        self.request_history.clear()
        self.response_times.clear()
        
        self.logger.info("Rate limiter reset")