/**
 * The narrow API the renderer can reach.
 *
 * `tauri-host.ts` implements it over Tauri commands. Nothing else in the
 * renderer talks to the host directly.
 */

import type { PermissionReport, Region, Source } from '@lumen/modules/capture/types'
import type { FrameSettings } from '@lumen/modules/frame/types'

export interface SessionStarted {
  readonly folder: string
  /** A still of exactly what the recorder is capturing. */
  readonly preview: string
}

export interface RecordingEntry {
  readonly name: string
  readonly folder: string
  readonly startedAt: number
  readonly sizeBytes: number
}

export interface LumenApi {
  // permissions
  getPermissions(): Promise<PermissionReport>
  requestScreenPermission(): Promise<boolean>
  quit(): Promise<void>

  // capture
  listSources(): Promise<Source[]>
  refreshScreens(): Promise<Source[]>
  captureThumbnail(sourceId: string): Promise<string>
  openScreenRecordingSettings(): Promise<void>
  openMicrophoneSettings(): Promise<void>
  openCameraSettings(): Promise<void>
  selectSource(sourceId: string, sourceName: string): Promise<void>
  clearSource(): Promise<void>
  /** A small live stream for the card the user clicked, not for the recorder. */
  beginPreview(
    sourceId: string,
    sourceName: string,
    region: Region | null,
  ): Promise<void>
  endPreview(): Promise<void>
  onPreviewFrame(handler: (frame: { id: string; image: string }) => void): () => void

  // session
  beginSession(frame: FrameSettings, region: Region | null): Promise<SessionStarted>
  beginCamera(extension: string): Promise<void>
  writeCameraChunk(base64: string): Promise<void>
  clearCamera(): Promise<void>
  beginMicrophone(extension: string): Promise<void>
  writeMicrophoneChunk(base64: string): Promise<void>
  clearMicrophone(): Promise<void>
  finishSession(durationSeconds: number): Promise<string>
  cancelSession(): Promise<void>
  onExportProgress(handler: (fraction: number) => void): () => void

  // library
  listRecordings(): Promise<RecordingEntry[]>
  playbackUrl(folder: string): Promise<string>
  deleteRecording(folder: string): Promise<void>
}
