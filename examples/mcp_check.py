# /// script
# dependencies = ["mcp>=1.20,<2"]
# ///
"""Test MCP against an open Cameo Craft window with agent access enabled.

Run with the path to the desktop executable as the sole argument. Use a fresh
A4 page. The example adds a heart badge in two edits. Undo twice to remove it.
"""

import argparse
import asyncio
import os
from datetime import timedelta
from pathlib import Path

from mcp import ClientSession, Implementation, StdioServerParameters, stdio_client

# A 64 × 64 monochrome heart. Send bytes inline so the app needs no file access.
HEART_PNG = (
    "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAAAAACPAi4CAAAAs0lEQVR42u2XOxLAIAgF9/6XJlWKEJCP"
    "Fo4jJWG3i/MeMjlsJ+AdSX7AvlKn3l4J+M14rwVgX3p7LQD70ttrAcXRAmgaVgmga9hFAG3DFVzBUYID"
    "fucN3sT5Z31eID1+pUBa/FKBdPhvQmnwiwVS53VKK/N+zEvy4ufBHG8k1RpvRd0Sb2blCu+E7TTupvU"
    "078b9LD/oCyl8WDhS/LixxHhUeWI+6kwhH5YuwoPzeuMVNOYBd8XCoCjmpQkAAAAASUVORK5CYII="
)


async def check(session: ClientSession):
    info = await session.initialize()
    names = {tool.name for tool in (await session.list_tools()).tools}
    print(info.serverInfo.name, info.protocolVersion, sorted(names))
    assert {"get_document", "draw_shapes", "trace_image"} <= names

    async def call(name, /, **args):
        result = await session.call_tool(name, args)
        if result.isError or result.structuredContent is None:
            raise RuntimeError(f"{name} failed: {result.content}")
        return result.structuredContent

    before = await call("get_document")
    start = before["object_count"]
    rim = dict(type="ellipse", x=25, y=25, width=100, height=100, fill="#156965", line="none")
    inset = dict(type="ellipse", x=32, y=32, width=86, height=86, fill="#FFF2D0", line="none")

    # Neither bad input may change the document, even after a valid first shape.
    for name, args in [
        ("draw_shapes", {"shapes": [rim, dict(inset, width=-1)]}),
        ("trace_image", {"image_base64": "bm90LWFuLWltYWdl"}),
    ]:
        result = await session.call_tool(name, args)
        assert result.isError, f"{name} accepted invalid input"
        unchanged = await call("get_document")
        assert unchanged == before, f"{name} changed the design on error"

    drawing = await call("draw_shapes", shapes=[rim, inset])
    assert drawing["object_count"] == start + 2 and len(drawing["added"]) == 2
    trace = await call(
        "trace_image", image_base64=HEART_PNG, name="Heart", mode="silhouette",
        x=50, y=50, width=50, fill="#D94852", line="none",
    )
    assert trace["object_count"] == start + 3 and len(trace["added"]) == 1
    assert trace["added"][0]["contours"] > 0

    after = await call("get_document", offset=start)
    objects = after["objects"]
    assert [o["type"] for o in objects] == ["ellipse", "ellipse", "trace"]
    assert [o["id"] for o in objects] == [o["id"] for o in drawing["added"] + trace["added"]]
    assert after["revision"] == trace["revision"] != before["revision"]
    print("Verified two shapes and a traced heart. Undo twice to remove the badge.")


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    path = parser.parse_args().executable.expanduser().resolve(strict=True)
    # The SDK filters environment variables. Match the app's Linux data location.
    keys = ("XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME")
    server = StdioServerParameters(
        command=str(path), args=["--mcp"], env={k: os.environ[k] for k in keys if k in os.environ}
    )
    client = Implementation(name="Cameo Craft example", version="1")
    async with stdio_client(server) as streams:
        async with ClientSession(*streams, client_info=client, read_timeout_seconds=timedelta(seconds=20)) as session:
            await check(session)


if __name__ == "__main__":
    asyncio.run(main())
