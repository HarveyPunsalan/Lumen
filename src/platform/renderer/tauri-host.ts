/**
 * The Tauri side of the renderer. Defines `window.lumen`, the one surface the
 * screens call, so the backend stays behind a narrow typed door.
 */

import type { LumenApi } from './api'

interface TauriEvent<T> {
  readonly payload: T
}

interface TauriGlobal {
  readonly core: {
    invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>
    convertFileSrc(path: string): string
  }
  readonly event: {
    listen<T>(event: string, handler: (event: TauriEvent<T>) => void): Promise<() => void>
  }
}

const tauri = (globalThis as { __TAURI__?: TauriGlobal }).__TAURI__

function requireTauri(): TauriGlobal {
  if (tauri === undefined) {
    throw new Error('Lumen was loaded outside its Tauri window.')
  }
  return tauri
}

const host = requireTauri()

const api: LumenApi = {
  getPermissions: () => host.core.invoke('get_permissions'),
  requestScreenPermission: () => host.core.invoke('request_screen_permission'),
  quit: () => host.core.invoke('quit_app'),

  listSources: () => host.core.invoke('list_sources'),
  refreshScreens: () => host.core.invoke('refresh_screens'),
  captureThumbnail: (sourceId) =>
    host.core.invoke('capture_thumbnail', { sourceId }),
  openScreenRecordingSettings: () => host.core.invoke('open_screen_recording_settings'),
  openMicrophoneSettings: () => host.core.invoke('open_microphone_settings'),
  openCameraSettings: () => host.core.invoke('open_camera_settings'),
  selectSource: (sourceId, sourceName) =>
    host.core.invoke('select_source', { sourceId, sourceName }),
  clearSource: () => host.core.invoke('clear_source'),
  beginPreview: (sourceId, sourceName, region) =>
    host.core.invoke('begin_preview', { sourceId, sourceName, region }),
  endPreview: () => host.core.invoke('end_preview'),
  onPreviewFrame: (handler) => {
    let stop: (() => void) | null = null
    let cancelled = false
    void host.event
      .listen<{ id: string; image: string }>('preview:frame', (event) => {
        handler(event.payload)
      })
      .then((unlisten) => {
        if (cancelled) unlisten()
        else stop = unlisten
      })
    return () => {
      cancelled = true
      stop?.()
    }
  },

  beginSession: (frame, region) =>
    host.core.invoke('begin_session', { frame, region }),
  beginCamera: (extension) => host.core.invoke('begin_camera', { extension }),
  writeCameraChunk: (base64) => host.core.invoke('write_camera_chunk', { base64 }),
  clearCamera: () => host.core.invoke('clear_camera'),
  beginMicrophone: (extension) => host.core.invoke('begin_microphone', { extension }),
  writeMicrophoneChunk: (base64) =>
    host.core.invoke('write_microphone_chunk', { base64 }),
  clearMicrophone: () => host.core.invoke('clear_microphone'),
  finishSession: (durationSeconds) =>
    host.core.invoke('finish_session', { durationSeconds }),
  cancelSession: () => host.core.invoke('cancel_session'),
  onExportProgress: (handler) => {
    let stop: (() => void) | null = null
    let cancelled = false
    void host.event
      .listen<{ fraction: number }>('export:progress', (event) => {
        handler(event.payload.fraction)
      })
      .then((unlisten) => {
        if (cancelled) unlisten()
        else stop = unlisten
      })
    return () => {
      cancelled = true
      stop?.()
    }
  },

  listRecordings: () => host.core.invoke('list_recordings'),
  playbackUrl: (folder) =>
    host.core
      .invoke<string>('library_playback_url', { folder })
      .then((path) => host.core.convertFileSrc(path)),
  deleteRecording: (folder) => host.core.invoke('delete_recording', { folder }),
}

window.lumen = api
