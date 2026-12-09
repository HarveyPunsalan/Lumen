/**
 * Pick what to record, then record it.
 *
 * Three modes, matching CONTEXT.md. Whole Screen follows whatever is on the
 * display. Selected Window stays locked to one app, and records all of it or a
 * Region inside it. Region mode draws a rectangle on a Display.
 *
 * How a screen looks is design.md. How the React works is react.md.
 */

import { useCallback, useEffect, useRef, useState } from 'react'
import type { CaptureMode, PermissionState, Region, Source } from '@lumen/modules/capture/types'
import type { FrameCorner, FrameSettings } from '@lumen/modules/frame/types'
import { CameraRecorder, chunkToBase64 } from '@lumen/modules/capture/renderer/camera'
import { MicrophoneRecorder } from '@lumen/modules/capture/renderer/microphone'
import { RegionSelector } from './RegionSelector'
import { WindowGrid } from './WindowGrid'
import { CaptureSettings } from './CaptureSettings'
import { RecordingControls } from './RecordingControls'
import { useLivePreview } from './useLivePreview'

type Status =
  | 'idle'
  | 'choosing-region'
  | 'cropping-window'
  | 'starting'
  | 'recording'
  | 'saved'
  | 'error'

function message(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause)
}

async function withTimeout<T>(
  work: Promise<T>,
  label: string,
  ms = 10_000,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    return await Promise.race([
      work,
      new Promise<never>((_resolve, reject) => {
        timer = setTimeout(() => {
          reject(new Error(`${label} did not respond within ${ms / 1000} seconds.`))
        }, ms)
      }),
    ])
  } finally {
    clearTimeout(timer)
  }
}

const MODES: ReadonlyArray<{ mode: CaptureMode; label: string; hint: string }> = [
  {
    mode: 'whole-screen',
    label: 'Whole Screen',
    hint: 'Records everything. Whatever you are looking at comes with you.',
  },
  {
    mode: 'selected-window',
    label: 'Selected Window',
    hint: 'Pick one app. Record all of it or just part of it, and it stays locked if you switch away.',
  },
  {
    mode: 'region',
    label: 'Region',
    hint: 'Drag a box. Only that part is in the file.',
  },
]

const WINDOW_ASK_GAP_MS = 3_500
const WINDOW_ASKS = 3
const STOP_TAIL_MS = 1_000

/** Where the capture choices are remembered between launches. */
const NARRATION_KEY = 'lumen.narration'
const FRAME_KEY = 'lumen.frame'
const FRAME_CORNER_KEY = 'lumen.frame.corner'
const FRAME_CORNERS: ReadonlyArray<FrameCorner> = [
  'top-left',
  'top-right',
  'bottom-left',
  'bottom-right',
]

function mergeSources(next: Source[], current: Source[]): Source[] {
  const previous = new Map(current.map((source) => [source.id, source]))
  const seen = new Set(next.map((source) => source.id))
  const merged = next.map((source) => {
    if (source.thumbnail !== '') return source
    const thumbnail = previous.get(source.id)?.thumbnail
    return thumbnail === undefined || thumbnail === ''
      ? source
      : { ...source, thumbnail }
  })
  for (const source of current) {
    if (source.kind === 'window' && !seen.has(source.id)) merged.push(source)
  }
  return merged
}

export function SourcePicker({
  progress,
  microphone,
  camera,
  onExportingChange,
  onSaved,
}: {
  progress: number
  microphone: PermissionState
  camera: PermissionState
  onExportingChange: (exporting: boolean) => void
  onSaved: () => void
}) {
  const [sources, setSources] = useState<Source[]>([])
  const [mode, setMode] = useState<CaptureMode>('whole-screen')
  const [status, setStatus] = useState<Status>('idle')
  const [error, setError] = useState<string | null>(null)
  const [folder, setFolder] = useState<string | null>(null)
  const [picked, setPicked] = useState<Source | null>(null)
  /** True while the window picker is still gathering windows. */
  const [looking, setLooking] = useState(false)
  const [region, setRegion] = useState<Region | null>(null)
  const [preview, setPreview] = useState('')
  const { liveFrame, watch, stop: stopPreview } = useLivePreview()
  const [cameraStream, setCameraStream] = useState<MediaStream | null>(null)
  const cameraRecorder = useRef<CameraRecorder | null>(null)
  const microphoneRecorder = useRef<MicrophoneRecorder | null>(null)
  const [exporting, setExporting] = useState(false)
  const [stopping, setStopping] = useState(false)
  const stoppingRef = useRef(false)
  const regionRequest = useRef(0)
  const [frame, setFrame] = useState<FrameSettings>(() => {
    const stored = localStorage.getItem(FRAME_CORNER_KEY)
    return {
      enabled: localStorage.getItem(FRAME_KEY) === 'on',
      corner: FRAME_CORNERS.includes(stored as FrameCorner)
        ? (stored as FrameCorner)
        : 'bottom-right',
      background: 'sharp',
    }
  })
  const [narration, setNarration] = useState(
    () => localStorage.getItem(NARRATION_KEY) === 'on',
  )

  useEffect(() => {
    localStorage.setItem(FRAME_KEY, frame.enabled ? 'on' : 'off')
    localStorage.setItem(FRAME_CORNER_KEY, frame.corner)
  }, [frame])

  useEffect(() => {
    localStorage.setItem(NARRATION_KEY, narration ? 'on' : 'off')
  }, [narration])

  // Screens are reliable and arrive in one ask. Windows do not; the window
  // picker asks again while it is open. See the effect below.
  useEffect(() => {
    void window.lumen
      .listSources()
      .then((next) => setSources((current) => mergeSources(next, current)))
      .catch((cause: unknown) => {
        setError(message(cause))
        setStatus('error')
      })
  }, [])

  // macOS hands back a different subset of windows on each ask. Ask a few more
  // times while the window picker is open, spaced far enough apart for the
  // enumerations not to overlap, and let the merged directory fill the grid.
  // Never ask while a capture is starting or running: enumerating windows
  // mid-capture is unnecessary and can interfere with the stream.
  useEffect(() => {
    if (mode !== 'selected-window' || status !== 'idle') return

    setLooking(true)
    let cancelled = false
    let asks = 0

    const timer = setInterval(() => {
      asks += 1
      if (asks >= WINDOW_ASKS) {
        clearInterval(timer)
        setLooking(false)
      }
      void window.lumen
        .listSources()
        .then((next) => {
          if (!cancelled) setSources((current) => mergeSources(next, current))
        })
        .catch(() => {
          // The first ask reports errors. A failed refresh only means no new
          // windows this round, so the tiles already shown stay.
        })
    }, WINDOW_ASK_GAP_MS)

    return () => {
      cancelled = true
      clearInterval(timer)
      setLooking(false)
    }
  }, [mode, status])

  // Leaving the Record screen must not leave a capture running.
  useEffect(
    () => () => {
      stopPreview()
    },
    [stopPreview],
  )

  // Derived, not stored: the picker only needs the two kinds separately.
  const screens = sources.filter((source) => source.kind === 'screen')
  const windows = sources.filter((source) => source.kind === 'window')

  async function chooseMode(next: CaptureMode) {
    setError(null)
    stopPreview()
    if (next === 'region') {
      const request = regionRequest.current + 1
      regionRequest.current = request
      try {
        // The photo is taken now, not at launch. The box is drawn on it, so a
        // stale photo records a different area than the user selected.
        const fresh = await window.lumen.refreshScreens()
        if (request !== regionRequest.current) return
        if (fresh[0] === undefined) {
          setError('No Display was found.')
          return
        }
        setSources((current) => [
          ...current.filter((source) => source.kind !== 'screen'),
          ...fresh,
        ])
        setStatus('choosing-region')
      } catch (cause) {
        if (request !== regionRequest.current) return
        setError(message(cause))
        setStatus('error')
      }
      return
    }

    regionRequest.current += 1
    setMode(next)
    const nextPicked = next === 'whole-screen' ? (screens[0] ?? null) : null
    setPicked(nextPicked)
    // A Region belongs to one Target, so it never follows the user to another.
    setRegion(null)
    setStatus('idle')
    // The picked Display can go live too, same as a Window tile. Without this
    // the recording screen only ever has the still taken when the Session
    // started.
    if (nextPicked !== null) watch(nextPicked.id, nextPicked.name, null)
  }

  async function start(target: Source | null) {
    let sessionStarted = false
    try {
      stoppingRef.current = false
      setStopping(false)
      setStatus('starting')
      setError(null)

      if (target === null) return

      // macOS asks for the microphone the first time it is actually used.
      // Opening it before the screen starts means a refusal is an error the
      // user can see, not a Recording with no voice.
      let microphoneRecorderForThisSession: MicrophoneRecorder | null = null
      if (narration) {
        microphoneRecorderForThisSession = new MicrophoneRecorder()
        microphoneRecorder.current = microphoneRecorderForThisSession
        await withTimeout(
          microphoneRecorderForThisSession.open(),
          'Opening the microphone',
          30_000,
        )
      }

      // Open the camera before the screen starts, so the permission prompt is
      // not a silent hole at the beginning of the Recording.
      let cameraRecorderForThisSession: CameraRecorder | null = null
      if (frame.enabled) {
        if (camera === 'denied' || camera === 'restricted') {
          throw new Error(
            'Camera access is off. Turn it on in System Settings, or turn Frame off.',
          )
        }
        cameraRecorderForThisSession = new CameraRecorder()
        cameraRecorder.current = cameraRecorderForThisSession
        await withTimeout(
          cameraRecorderForThisSession.open(),
          'Opening the camera',
          30_000,
        )
        setCameraStream(cameraRecorderForThisSession.preview)
      }

      // The id goes first and the title second. On macOS 26 a window id can go
      // stale between the list and the click, and the backend resolves the
      // title against what it enumerated.
      await withTimeout(
        window.lumen.selectSource(target.id, target.name),
        'Selecting the source',
      )

      const session = await withTimeout(
        window.lumen.beginSession(frame, region),
        'Starting the capture',
        20_000,
      )
      sessionStarted = true

      if (cameraRecorderForThisSession !== null) {
        await withTimeout(
          window.lumen.beginCamera(cameraRecorderForThisSession.fileExtension),
          'Starting the camera',
          10_000,
        )
        await cameraRecorderForThisSession.start(async (chunk) => {
          await window.lumen.writeCameraChunk(await chunkToBase64(chunk))
        })
      }

      if (microphoneRecorderForThisSession !== null) {
        await withTimeout(
          window.lumen.beginMicrophone(microphoneRecorderForThisSession.fileExtension),
          'Starting the microphone',
          10_000,
        )
        await microphoneRecorderForThisSession.start(async (chunk) => {
          await window.lumen.writeMicrophoneChunk(await chunkToBase64(chunk))
        })
      }

      setPicked(target)
      setFolder(session.folder)
      setPreview(session.preview)
      setStatus('recording')
    } catch (cause) {
      cameraRecorder.current?.dispose()
      cameraRecorder.current = null
      setCameraStream(null)
      microphoneRecorder.current?.dispose()
      microphoneRecorder.current = null
      if (sessionStarted) {
        await window.lumen.cancelSession().catch(() => {})
      }
      setError(message(cause))
      setStatus('error')
    }
  }

  const stop = useCallback(async (seconds: number) => {
    if (stoppingRef.current) return
    stoppingRef.current = true
    setStopping(true)

    try {
      setExporting(true)
      onExportingChange(true)

      await new Promise((resolve) => setTimeout(resolve, STOP_TAIL_MS))

      const activeCamera = cameraRecorder.current
      cameraRecorder.current = null
      if (activeCamera !== null) {
        try {
          await withTimeout(activeCamera.stop(), 'Closing the camera', 20_000)
        } catch {
          activeCamera.dispose()
          await window.lumen.clearCamera().catch(() => {})
        }
      }
      setCameraStream(null)

      const activeMicrophone = microphoneRecorder.current
      microphoneRecorder.current = null
      if (activeMicrophone !== null) {
        try {
          await withTimeout(activeMicrophone.stop(), 'Closing the microphone', 20_000)
        } catch {
          activeMicrophone.dispose()
          await window.lumen.clearMicrophone().catch(() => {})
        }
      }

      const output = await withTimeout(
        window.lumen.finishSession(seconds),
        'Saving the recording',
        300_000,
      )
      await window.lumen.clearSource()
      setFolder(output)
      setStatus('saved')
      onSaved()
    } catch (cause) {
      cameraRecorder.current?.dispose()
      cameraRecorder.current = null
      setCameraStream(null)
      await window.lumen.clearCamera().catch(() => {})
      microphoneRecorder.current?.dispose()
      microphoneRecorder.current = null
      await window.lumen.clearMicrophone().catch(() => {})
      setError(message(cause))
      setStatus('error')
    } finally {
      stopPreview()
      setExporting(false)
      onExportingChange(false)
    }
  }, [onExportingChange, onSaved, stopPreview])

  if (status === 'choosing-region') {
    const screen = screens[0]
    if (screen === undefined) return null
    return (
      <RegionSelector
        target={screen}
        onCancel={() => setStatus('idle')}
        onConfirm={(pickedRegion) => {
          setRegion(pickedRegion)
          setMode('region')
          setPicked(screen)
          setStatus('idle')
          // The box is settled, so the preview can be live and already cropped.
          watch(screen.id, screen.name, pickedRegion)
        }}
      />
    )
  }

  if (status === 'cropping-window') {
    if (picked === null) return null
    return (
      <RegionSelector
        target={picked}
        onCancel={() => setStatus('idle')}
        onConfirm={(pickedRegion) => {
          setRegion(pickedRegion)
          setStatus('idle')
          watch(picked.id, picked.name, pickedRegion)
        }}
      />
    )
  }

  if (status === 'recording' && picked !== null) {
    const target = region === null ? undefined : region
    const live = liveFrame?.id === picked.id ? liveFrame.image : ''
    return (
      <RecordingControls
        source={picked}
        region={target ?? null}
        preview={live === '' ? preview : live}
        cameraStream={cameraStream}
        frame={frame}
        folder={folder}
        exporting={exporting}
        stopping={stopping}
        progress={progress}
        onStop={stop}
      />
    )
  }

  const handleSelect = (source: Source) => {
    setPicked(source)
    setRegion(null)
  }

  const handleWatch = (source: Source) => {
    watch(source.id, source.name, null)
  }

  const handleThumbnail = (source: Source, thumbnail: string) => {
    setSources((current) =>
      current.map((entry) =>
        entry.id === source.id ? { ...entry, thumbnail } : entry,
      ),
    )
    setPicked((current) =>
      current?.id === source.id ? { ...current, thumbnail } : current,
    )
  }

  return (
    <div className="p-8">
      <h1 className="text-lg font-medium">Record</h1>
      <p className="mt-1 text-sm text-neutral-500">Choose what gets recorded.</p>

      {error !== null && (
        <div className="mt-4 rounded-md border border-red-900 bg-red-950/40 p-3">
          <p className="text-sm text-red-200">{error}</p>
        </div>
      )}

      {status === 'saved' && error === null && (
        <p className="mt-4 rounded-md border border-neutral-800 bg-neutral-900 p-3 text-sm text-neutral-300">
          Saved to {folder}
        </p>
      )}

      <div className="mt-6 flex gap-3">
        {MODES.map((entry) => (
          <button
            key={entry.mode}
            onClick={() => {
              void chooseMode(entry.mode)
            }}
            className={`flex-1 rounded-lg border p-4 text-left ${
              mode === entry.mode
                ? 'border-neutral-100 bg-neutral-900'
                : 'border-neutral-800 hover:border-neutral-600'
            }`}
          >
            <span className="block text-sm font-medium">{entry.label}</span>
            <span className="mt-1 block text-xs text-neutral-500">{entry.hint}</span>
          </button>
        ))}
      </div>

      {mode === 'selected-window' && (
        <div className="mt-6">
          <h2 className="text-sm font-medium text-neutral-300">Pick an app</h2>
          <WindowGrid
            windows={windows}
            picked={picked}
            looking={looking}
            liveFrame={liveFrame}
            onSelect={handleSelect}
            onWatch={handleWatch}
            onThumbnail={handleThumbnail}
          />
        </div>
      )}

      {region !== null && picked !== null && (
        <p className="mt-4 text-xs text-neutral-500">
          Region {Math.round(region.width * 100)}% × {Math.round(region.height * 100)}% of{' '}
          {picked.name}
        </p>
      )}

      <CaptureSettings
        narration={narration}
        setNarration={setNarration}
        frame={frame}
        setFrame={setFrame}
        microphone={microphone}
        camera={camera}
      />

      <div className="mt-4 flex items-center gap-4">
        {mode === 'selected-window' && picked !== null && (
          <button
            onClick={() => {
              setError(null)
              setStatus('cropping-window')
            }}
            className="rounded-md border border-neutral-700 px-4 py-2 text-sm font-medium text-neutral-200 hover:border-neutral-500"
          >
            {region === null ? 'Record only part of it' : 'Adjust the region'}
          </button>
        )}
        <button
          onClick={() => {
            if (picked !== null) void start(picked)
          }}
          disabled={picked === null || status === 'starting'}
          className="rounded-md bg-red-600 px-4 py-2 text-sm font-medium text-white disabled:bg-neutral-800 disabled:text-neutral-500"
        >
          {status === 'starting' ? 'Starting...' : 'Start recording'}
        </button>
        {picked !== null && (
          <span className="text-xs text-neutral-600">Recording {picked.name}</span>
        )}
      </div>
    </div>
  )
}