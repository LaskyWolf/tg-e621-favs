"""What talking to the web services shares: retries, their limits, and the errors that fail one message."""
import asyncio

import httpx
from PIL import Image
from telethon.errors import RPCError

# Seconds to wait before each new try after a timeout, a dropped connection or a server error.
RETRY_WAITS = (2, 5, 10)
TEMPORARY = {500, 502, 503, 504}
MAX_IMAGE_BYTES = 50 * 1024 * 1024
# RPCError: Telegram refused one request, such as a download whose file reference expired; only that message fails.
FAILURES = (httpx.HTTPError, OSError, Image.DecompressionBombError, RPCError,
            ValueError, TypeError, KeyError, AttributeError)


class LimitReached(Exception):
    """A service keeps refusing requests, so later messages would fail too and the run stops."""


def may_resend(error, lost_answers):
    """Whether a request that failed with this transport error can be sent again: always when a lost answer
    costs nothing, otherwise only when the request never reached the service."""
    return lost_answers or isinstance(error, (httpx.ConnectError, httpx.ConnectTimeout))


async def patiently(send, *args, lost_answers=True, failed=None, **options):
    """`await send(*args, **options)`, tried again after RETRY_WAITS when the answer is a timeout, a
    dropped connection or a server error (500, 502, 503, 504). The last try's answer or error is kept.

    With `lost_answers=False`, a request that may have reached the service but whose answer never came
    is not sent again: SauceNAO counts such a search. Each failed try is added to `failed`, a list, when given.
    """
    for wait in (*RETRY_WAITS, None):
        try:
            response = await send(*args, **options)
        except httpx.TransportError as error:
            if wait is None or not may_resend(error, lost_answers):
                raise
            problem = error
        else:
            if response.status_code not in TEMPORARY or wait is None:
                return response
            problem = response.status_code
        if failed is not None:
            failed.append(problem)
        await asyncio.sleep(wait)

