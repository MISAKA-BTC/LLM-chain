"""Single-use downstream TCP delay for an isolated builder's Borsh WebSocket."""
import asyncio
import concurrent.futures
import hashlib
from contextlib import closing
from pathlib import Path
import threading
import time


class BuilderRpcDelay:
    def __init__(self, index, milliseconds, workers):
        if not 0 <= index < len(workers) or not 0 < milliseconds <= 60000:
            raise ValueError('expected a worker index and a delay of 1 to 60000 ms')
        command = workers[index]
        if 'follow-paid-claim' not in command:
            raise ValueError('delay requires a funded award worker')
        host, port = command[command.index('--rpc') + 1].split(':')
        if host != '127.0.0.1':
            raise ValueError('builder RPC must be on loopback')
        self.index = index
        self.port = int(port)
        self.packet = Path(command[command.index('--output-packet') + 1])
        if self.packet.exists():
            raise ValueError('delay drill requires a fresh award packet output')
        self.milliseconds = milliseconds
        self.ready = concurrent.futures.Future()
        self.delivery = concurrent.futures.Future()
        self.armed = True

    def __enter__(self):
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()
        self.endpoint = self.ready.result(timeout=10)
        return self

    def __exit__(self, *_):
        self.loop.call_soon_threadsafe(self.stop.set)
        self.thread.join()

    def _run(self):
        try:
            asyncio.run(self._serve())
        except Exception as error:
            for future in (self.ready, self.delivery):
                if not future.done():
                    future.set_exception(error)

    async def _serve(self):
        self.loop = asyncio.get_running_loop()
        self.stop = asyncio.Event()
        async with await asyncio.start_server(self._connection, '127.0.0.1', 0) as server:
            port = server.sockets[0].getsockname()[1]
            self.ready.set_result(f'127.0.0.1:{port}')
            await self.stop.wait()

    async def _connection(self, client, downstream):
        with closing(downstream):
            try:
                server, upstream = await asyncio.open_connection('127.0.0.1', self.port)
            except OSError:
                return
            with closing(upstream):
                tasks = [asyncio.create_task(self._upload(client, upstream)),
                         asyncio.create_task(self._download(server, downstream))]
                try:
                    await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
                finally:
                    for task in tasks:
                        task.cancel()
                    await asyncio.gather(*tasks, return_exceptions=True)

    async def _upload(self, client, upstream):
        while data := await client.read(65536):
            upstream.write(data)
            await upstream.drain()

    async def _download(self, server, downstream):
        handshake = await server.readuntil(b'\r\n\r\n')
        downstream.write(handshake)
        await downstream.drain()
        if handshake.split(b' ', 2)[1] != b'101':
            return
        # Delay the existing monitoring connection. New connections used by the
        # submit path can complete their own handshake and typed receipt checks.
        monitor = not self.packet.exists()
        while True:
            header = await server.readexactly(2)
            length = header[1] & 127
            extra = await server.readexactly({126: 2, 127: 8}.get(length, 0))
            if extra:
                length = int.from_bytes(extra, 'big')
            mask = await server.readexactly(4 if header[1] & 128 else 0)
            delayed = self.armed and monitor and length > 0 and header[0] & 15 == 2 and self.packet.is_file()
            if delayed:
                self.armed = False
                packet_digest = hashlib.sha256(self.packet.read_bytes()).hexdigest()
                started = time.monotonic_ns()
                await asyncio.sleep(self.milliseconds / 1000)
                held = time.monotonic_ns() - started
            downstream.write(header + extra + mask)
            remaining = length
            while remaining:
                chunk = await server.readexactly(min(remaining, 65536))
                downstream.write(chunk)
                await downstream.drain()
                remaining -= len(chunk)
            await downstream.drain()
            if delayed:
                self.delivery.set_result(dict(requestedMs=self.milliseconds, heldNs=held, packetSha256=packet_digest, frameBytes=length))
