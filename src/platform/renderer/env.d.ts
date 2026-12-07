/// <reference types="vite/client" />

import type { LumenApi } from './api'

declare global {
  interface Window {
    lumen: LumenApi
  }
}

export {}
