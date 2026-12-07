"""Reading what the page sends: its requests come from a browser, so every value is checked."""
from aiohttp import web


async def body(request):
    try:
        data = await request.json()
    except ValueError:
        raise web.HTTPBadRequest(text="Send JSON.")
    if not isinstance(data, dict):
        raise web.HTTPBadRequest(text="Send a JSON object.")
    return data


def whole(value):
    """Whether a JSON value is a whole number: JSON's true and false are ints to Python, but not to the page."""
    return isinstance(value, int) and not isinstance(value, bool)


def number_in_path(request, name):
    """The whole number in a part of the address, or 404 Not Found."""
    try:
        return int(request.match_info[name])
    except ValueError:
        raise web.HTTPNotFound()
