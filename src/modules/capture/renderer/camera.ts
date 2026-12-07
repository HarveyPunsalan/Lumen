/**
 * Records the camera while a Session runs, so the backend can draw the Frame
 * onto the finished recording. The screen itself is recorded natively; this
 * file only supplies the camera picture.
 */

export class CameraRecorder {
  private stream: MediaStream | null = null
  private recorder: MediaRecorder | null = null
  private finished: Promise<void> | null = null
  private readonly pending = new Set<Promise<void>>()
  private extension = 'mp4'

  get preview(): MediaStream | null {
    return this.stream
  }

  get fileExtension(): string {
    return this.extension
  }

  async open(): Promise<void> {
    let stream: MediaStream
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: {
          width: { ideal: 640 },
          height: { ideal: 480 },
          frameRate: { ideal: 30 },
        },
        audio: false,
      })
    } catch (cause) {
      const detail = cause instanceof Error ? cause.message : String(cause)
      throw new Error(`The camera could not be opened: ${detail}`)
    }
    this.stream = stream

    const candidates = [
      'video/mp4;codecs=avc1.42E01E',
      'video/mp4',
      'video/webm;codecs=vp9',
      'video/webm',
    ]
    const supported = candidates.find((type) => MediaRecorder.isTypeSupported(type))
    this.recorder = new MediaRecorder(
      stream,
      supported === undefined ? undefined : { mimeType: supported },
    )
    const actual = this.recorder.mimeType || supported || ''
    this.extension = actual.includes('webm') ? 'webm' : actual.includes('quicktime') ? 'mov' : 'mp4'
  }

  async start(onChunk: (chunk: Blob) => Promise<void>): Promise<void> {
    const recorder = this.recorder
    if (recorder === null) throw new Error('The camera was not opened.')

    this.finished = new Promise((resolve) => {
      recorder.addEventListener('stop', () => resolve(), { once: true })
    })
    recorder.addEventListener('dataavailable', (event) => {
      if (event.data.size === 0) return
      const write = onChunk(event.data).catch(() => {
        // A lost camera chunk loses a second of the Frame, not the Recording.
      })
      this.pending.add(write)
      void write.finally(() => this.pending.delete(write))
    })
    recorder.start(1000)
  }

  /** Stops the recorder and waits for its last chunk to reach the backend. */
  async stop(): Promise<void> {
    if (this.recorder !== null && this.recorder.state !== 'inactive') {
      this.recorder.stop()
    }
    await this.finished
    await Promise.all(this.pending)
    this.release()
  }

  dispose(): void {
    if (this.recorder !== null && this.recorder.state !== 'inactive') {
      try {
        this.recorder.stop()
      } catch {
        // Already stopped.
      }
    }
    this.release()
  }

  private release(): void {
    for (const track of this.stream?.getTracks() ?? []) track.stop()
    this.stream = null
    this.recorder = null
    this.finished = null
    this.pending.clear()
  }
}

/** IPC carries text; a camera chunk is only a few hundred kilobytes. */
export async function chunkToBase64(chunk: Blob): Promise<string> {
  const bytes = new Uint8Array(await chunk.arrayBuffer())
  let binary = ''
  const step = 0x8000
  for (let offset = 0; offset < bytes.length; offset += step) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + step))
  }
  return btoa(binary)
}
