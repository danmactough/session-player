import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { execFile } from "node:child_process";
import { resolve } from "node:path";

export default defineConfig({
  plugins: [react(), {
    name: "mapping-inspector",
    configureServer(server) {
      server.middlewares.use("/inspect", (req, res) => {
        if (req.method !== "POST" || req.headers.origin !== `http://${req.headers.host}`) { res.writeHead(403).end(); return; }
        let body = "";
        req.on("data", chunk => { body += chunk; if (body.length > 16384) req.destroy(); });
        req.on("end", () => {
          let directory: string;
          try { directory = JSON.parse(body).directory; if (typeof directory !== "string" || !directory.trim()) throw new Error(); }
          catch { res.writeHead(400).end("A directory is required"); return; }
          execFile(resolve(process.env.CARGO_TARGET_DIR || "src-tauri/target", "debug/examples/mapping_inspector"), [directory], { maxBuffer: 256 * 1024 * 1024 }, (error, stdout, stderr) => {
            if (error) { res.writeHead(400).end(stderr || error.message); return; }
            res.setHeader("Content-Type", "application/json"); res.end(stdout);
          });
        });
      });
    },
  }],
  server: { host: "127.0.0.1", port: 1421, strictPort: true },
});
