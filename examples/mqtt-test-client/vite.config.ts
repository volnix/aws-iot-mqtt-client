// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// The dev and preview servers listen on this computer only. The page handles AWS
// credentials, so don't widen these binds; use an SSH tunnel to reach it from elsewhere.
const host = "127.0.0.1";

export default defineConfig({
  // Relative asset paths, so the built site works from any folder or URL path.
  base: "./",
  plugins: [react()],
  server: { host, port: 5173, strictPort: true },
  preview: { host, port: 4173, strictPort: true },
});
