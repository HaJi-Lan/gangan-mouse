"""Serve the OAS annotator from the desktop's active runtime directory."""

from contextlib import asynccontextmanager
import os
from pathlib import Path
import sys
import threading
from starlette.datastructures import Headers
from starlette.responses import PlainTextResponse, Response


HOST = '127.0.0.1'
PORT = 22288
ORIGIN = f'http://{HOST}:{PORT}'


class LocalBrowserOrigin:
    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope['type'] in ('http', 'websocket'):
            origin = Headers(scope=scope).get('origin')
            if origin is not None and origin != ORIGIN:
                if scope['type'] == 'websocket':
                    await send({'type': 'websocket.close', 'code': 1008})
                else:
                    await PlainTextResponse('Forbidden origin', status_code=403)(scope, receive, send)
                return
        await self.app(scope, receive, send)


def main():
    import uvicorn
    from fastapi import FastAPI
    from starlette.middleware.trustedhost import TrustedHostMiddleware
    from starlette.staticfiles import StaticFiles

    sys.path.insert(0, str(Path.cwd()))
    from scrolls_cycle import install_config_models
    from native_ocr import uses_native_ocr
    from native_backend import install_native_backend

    install_config_models()
    native = install_native_backend()

    from annotator.tool import annotator_manager
    from annotator.tool_router import tool_app
    from module.server.setting import State

    @asynccontextmanager
    async def lifespan(app):
        try:
            yield
        finally:
            try:
                annotator_manager.close()
            finally:
                ocr = sys.modules.get('module.ocr.rpc')
                if ocr is not None:
                    ocr.shutdown_ocr_server()
                if native is not None:
                    native.close()

    app = FastAPI(lifespan=lifespan, docs_url=None, redoc_url=None, openapi_url=None)
    app.add_middleware(LocalBrowserOrigin)
    app.add_middleware(TrustedHostMiddleware, allowed_hosts=[HOST])
    app.include_router(tool_app)
    app.mount('/tool/annotator/static', StaticFiles(directory=annotator_manager.static_dir() / 'static'))

    @app.get('/tool/annotator/ready')
    async def annotator_ready():
        return Response(status_code=204, headers={'X-Gangan-Desktop-Pid': os.getenv('GANGAN_DESKTOP_PID', '')})

    server = uvicorn.Server(uvicorn.Config(
        app, host=HOST, port=PORT, proxy_headers=False, access_log=False, timeout_graceful_shutdown=1,
    ))

    def watch_desktop():
        sys.stdin.buffer.read()
        server.should_exit = True

    threading.Thread(target=watch_desktop, daemon=True).start()
    if State.deploy_config.UseOcrServer and State.deploy_config.StartOcrServer and not uses_native_ocr(State.deploy_config):
        from module.ocr.rpc import ensure_ocr_server_started

        ensure_ocr_server_started()
    server.run()


if __name__ == '__main__':
    main()
