/**
 * Records the narrator's voice beside the native screen recording.
 *
 * ScreenCaptureKit's file recorder cannot carry a microphone track, so the
 * voice is captured here and joined to the finished MP4 by the backend.
 */

export class MicrophoneRecorder {
  private stream: MediaStream | null = null
  private recorder: MediaRecorder | null = null
  private finished: Promise<void> | null = null
  private readonly pending = new Set<Promise<void>>()
  private extension = 'm4a'

  get fileExtension(): string {
    return this.extension
  }

  async open(): Promise<void> {
    let stream: MediaStream
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true })
    } catch (cause) {
      const detail = cause instanceof Error ? cause.message : String(cause)
      throw new Error(`The microphone could not be opened: ${detail}`)
    }
    this.stream = stream

    const candidates = [
      'audio/mp4;codecs=mp4a.40.2',
      'audio/mp4',
      'audio/webm;codecs=opus',
      'audio/webm',
    ]
    const supported = candidates.find((type) => MediaRecorder.isTypeSupported(type))
    this.recorder = new MediaRecorder(
      stream,
      supported === undefined ? undefined : { mimeType: supported },
    )
    const actual = this.recorder.mimeType || supported || ''
    this.extension = actual.includes('webm')
      ? 'webm'
      : actual.includes('quicktime')
        ? 'mov'
        : 'm4a'
  }

  async start(onChunk: (chunk: Blob) => Promise<void>): Promise<void> {
    const recorder = this.recorder
    if (recorder === null) throw new Error('The microphone was not opened.')

    this.finished = new Promise((resolve) => {
      recorder.addEventListener('stop', () => resolve(), { once: true })
    })
    recorder.addEventListener('dataavailable', (event) => {
      if (event.data.size === 0) return
      const write = onChunk(event.data).catch(() => {
        // A lost narration chunk is a gap in the voice, not a lost Recording.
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
