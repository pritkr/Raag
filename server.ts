/**
 * @license
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { spawn, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import express from 'express';
import { createServer as createViteServer } from 'vite';

function parseArg(flag: string): string | undefined {
  const idx = process.argv.indexOf(flag);
  if (idx !== -1 && idx + 1 < process.argv.length) {
    return process.argv[idx + 1];
  }
  const prefix = `${flag}=`;
  const hit = process.argv.find((arg) => arg.startsWith(prefix));
  return hit ? hit.slice(prefix.length) : undefined;
}

function resolvePort(): number {
  const cliPort = parseArg('--port') ?? parseArg('-p');
  if (cliPort && /^\d+$/.test(cliPort)) {
    return Number(cliPort);
  }
  const envPort = process.env.PORT;
  const nginxPort = process.env.NGINX_PORT;
  if (envPort && /^\d+$/.test(envPort) && envPort !== nginxPort) {
    return Number(envPort);
  }
  const defaultAppPort = process.env.DEFAULT_APP_PORT;
  if (defaultAppPort && /^\d+$/.test(defaultAppPort)) {
    return Number(defaultAppPort);
  }
  return 3000;
}

const PORT = resolvePort();
const HOST = parseArg('--host') ?? '0.0.0.0';
const NSH_PORT = Number(process.env.NSH_PREVIEW_PORT ?? 3001);
const NSH_ORIGIN = `http://127.0.0.1:${NSH_PORT}`;

let nshProc: ChildProcess | null = null;
let nshStartPromise: Promise<void> | null = null;

function findNshPreviewBinary(): string | null {
  const candidates = [
    process.env.NSH_PREVIEW_BIN,
    path.resolve('target/release/nsh_preview'),
    path.resolve('target/debug/nsh_preview'),
    '/tmp/raag-target/release/nsh_preview',
    '/tmp/raag-target/debug/nsh_preview',
  ].filter((p): p is string => Boolean(p));
  for (const bin of candidates) {
    if (fs.existsSync(bin)) {
      return bin;
    }
  }
  return null;
}

async function isNshReady(): Promise<boolean> {
  try {
    const res = await fetch(`${NSH_ORIGIN}/api/nsh/tree`, {
      signal: AbortSignal.timeout(1500),
    });
    return res.ok;
  } catch {
    return false;
  }
}

function ensureNshPreviewRunning(): Promise<void> {
  if (nshStartPromise) {
    return nshStartPromise;
  }
  nshStartPromise = (async () => {
    if (await isNshReady()) {
      return;
    }
    const bin = findNshPreviewBinary();
    if (!bin) {
      console.warn('[server] Pure Rust nsh_preview binary not built yet; waiting for build.');
      return;
    }
    if (!nshProc) {
      nshProc = spawn(bin, [], {
        env: { ...process.env, NSH_PREVIEW_PORT: String(NSH_PORT) },
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      nshProc.stdout?.on('data', (d) => process.stdout.write(`[nsh_preview] ${d}`));
      nshProc.stderr?.on('data', (d) => process.stderr.write(`[nsh_preview] ${d}`));
      nshProc.on('exit', (code) => {
        console.log(`[server] nsh_preview exited with code ${code}`);
        nshProc = null;
      });
    }

    for (let i = 0; i < 80; i++) {
      if (await isNshReady()) {
        return;
      }
      await new Promise((r) => setTimeout(r, 100));
    }
  })().finally(() => {
    nshStartPromise = null;
  });
  return nshStartPromise;
}

async function main(): Promise<void> {
  // Kick off Pure Rust NSH preview host in the background so Express binds port 3000 immediately.
  void ensureNshPreviewRunning();

  const app = express();
  app.use(express.json({ limit: '256kb' }));

  app.get('/api/health', async (_req, res) => {
    const nshReady = await isNshReady();
    res.json({ ok: true, nshReady });
  });

  // Stream live SSE scene version notifications from the Pure Rust NSH Engine
  app.get('/api/nsh/events', async (req, res) => {
    const controller = new AbortController();
    req.on('close', () => controller.abort());
    try {
      if (!(await isNshReady())) {
        await ensureNshPreviewRunning();
      }
      const upstream = await fetch(`${NSH_ORIGIN}/api/nsh/events`, {
        headers: { accept: 'text/event-stream' },
        signal: controller.signal,
      });
      if (!upstream.ok || !upstream.body) {
        res.status(503).end();
        return;
      }
      res.setHeader('Content-Type', 'text/event-stream');
      res.setHeader('Cache-Control', 'no-cache, no-transform');
      res.setHeader('Connection', 'keep-alive');
      res.setHeader('X-Accel-Buffering', 'no');
      res.flushHeaders();

      const reader = upstream.body.getReader();
      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done || res.writableEnded) break;
          res.write(Buffer.from(value));
        }
      } finally {
        reader.releaseLock();
      }
      if (!res.writableEnded) {
        res.end();
      }
    } catch {
      if (!res.headersSent) {
        res.status(503).end();
      } else if (!res.writableEnded) {
        res.end();
      }
    }
  });

  // Proxy live Pure Rust NSH Engine MountBatch & Event API
  app.all('/api/nsh/*splat', async (req, res) => {
    try {
      if (!(await isNshReady())) {
        await ensureNshPreviewRunning();
      }
      const targetUrl = `${NSH_ORIGIN}${req.originalUrl}`;
      const init: RequestInit = {
        method: req.method,
        headers: { 'content-type': 'application/json' },
      };
      if (req.method !== 'GET' && req.method !== 'HEAD') {
        init.body = JSON.stringify(req.body ?? {});
      }
      const upstream = await fetch(targetUrl, init);
      const text = await upstream.text();
      res
        .status(upstream.status)
        .type(upstream.headers.get('content-type') ?? 'application/json')
        .send(text);
    } catch {
      res.status(503).json({
        error: 'Pure Rust NSH Preview Engine is starting up',
        detail: 'Waiting for the local Pure Rust preview binary on port ' + NSH_PORT,
      });
    }
  });

  // Serve standalone interactive state-machine visualizer directly
  app.get('/state-machines.html', (_req, res, next) => {
    const htmlPath = path.resolve('public/state-machines.html');
    if (fs.existsSync(htmlPath)) {
      return res.sendFile(htmlPath);
    }
    next();
  });

  // Serve built Android arm64-v8a APK directly from public/
  app.use(['/raag-arm64-debug.apk', '/resonance-arm64-debug.apk'], (_req, res, next) => {
    const candidates = [
      path.resolve('public/raag-arm64-debug.apk'),
      path.resolve('public/resonance-arm64-debug.apk'),
    ];
    const apkPath = candidates.find((p) => fs.existsSync(p));
    if (apkPath) {
      res.setHeader('Content-Type', 'application/vnd.android.package-archive');
      res.setHeader(
        'Content-Disposition',
        'attachment; filename="raag-arm64-debug.apk"',
      );
      return res.sendFile(apkPath);
    }
    next();
  });

  if (process.env.NODE_ENV !== 'production') {
    const vite = await createViteServer({
      server: { middlewareMode: true },
      appType: 'spa',
    });
    app.use(vite.middlewares);
  } else {
    app.use(express.static(path.resolve('dist')));
    app.get('/{*splat}', (_req, res) => {
      res.sendFile(path.resolve('dist/index.html'));
    });
  }

  app.listen(PORT, HOST, () => {
    console.log(`Raag NSH Host listening on http://${HOST}:${PORT}`);
  });
}

process.on('SIGTERM', () => {
  nshProc?.kill('SIGTERM');
  process.exit(0);
});
process.on('SIGINT', () => {
  nshProc?.kill('SIGINT');
  process.exit(0);
});

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
