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

type Status =
  | 'idle'
  | 'choosing-region'
  | 'cropping-window'
  | 'starting'
  | 'recording'
  | 'saved'
  | 'error'

function message(cause: unknown): string {
  // A Tauri command rejects with the plain string its Err carried.
  return cause instanceof Error ? cause.message : String(cause)
}

/**
 * Stop waiting on a promise that never settles.
 *
 * Every hang so far looked identical from the outside: a button that says
 * "Starting..." forever. That is the worst failure mode, because it is
 * indistinguishable from a slow machine. Anything longer than this is reported
 * as an error with the underlying message, so the cause is visible instead of
 * inferred.
 */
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

/**
 * How often the window picker asks for windows while it is open.
 *
 * macOS returns a different subset on each ask, and two asks closer together
 * than this tend to return the same subset. Three extra asks, after the one at
 * mount, are enough to collect the windows the first ask missed.
 */
const WINDOW_ASK_GAP_MS = 3_500
const WINDOW_ASKS = 3

/**
 * How much capture to keep after Stop.
 *
 * Stop freezes the clock immediately, but the encoded frame lags the screen by
 * a moment. Without this, the last click is visible in the file but its result
 * is not: the user clicks a file, it opens, Stop lands, and the video ends on
 * the click. One second is enough for the next repaint to be drawn and encoded.
 */
const STOP_TAIL_MS = 1_000

/** Where the narration choice is remembered between launches. */
const NARRATION_KEY = 'lumen.narration'

/** Where the Frame choice is remembered between launches. */
const FRAME_KEY = 'lumen.frame'
const FRAME_CORNER_KEY = 'lumen.frame.corner'

/**
 * macOS returns a different subset of windows on every ask. Keep the union
 * while the picker is open, and keep the stills already fetched.
 */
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

/** The four corners, with the words the user reads. */
const CORNERS: ReadonlyArray<{ corner: FrameCorner; label: string }> = [
  { corner: 'top-left', label: 'Top left' },
  { corner: 'top-right', label: 'Top right' },
  { corner: 'bottom-left', label: 'Bottom left' },
  { corner: 'bottom-right', label: 'Bottom right' },
]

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
  /** A still of the exact capture, taken when the Session starts. */
  const [preview, setPreview] = useState('')
  /** The latest frame of the small live stream, for the card just clicked. */
  const [liveFrame, setLiveFrame] = useState<{ id: string; image: string } | null>(null)
  const liveTarget = useRef<string | null>(null)
  /** The camera picture for the Frame preview. Null when Frame is off. */
  const [cameraStream, setCameraStream] = useState<MediaStream | null>(null)
  const cameraRecorder = useRef<CameraRecorder | null>(null)
  const microphoneRecorder = useRef<MicrophoneRecorder | null>(null)
  const [exporting, setExporting] = useState(false)
  // Windows are listed without pictures so the picker opens at once. Each
  // tile asks for its own still in the background, once.
  const requestedThumbnails = useRef(new Set<string>())
  /**
   * Whether the next Session records the user's voice. Off until asked for,
   * then remembered, because nothing should be recorded unless it was chosen.
   */
  const [narration, setNarration] = useState(() => localStorage.getItem(NARRATION_KEY) === 'on')

  // Remember the choice, so the user sets it once rather than every Session.
  useEffect(() => {
    localStorage.setItem(NARRATION_KEY, narration ? 'on' : 'off')
  }, [narration])
  /**
   * Whether the next Session draws the Frame, and in which corner. Off until
   * asked for, then remembered: the camera never opens by itself. The
   * background stays sharp until a processor is benchmarked.
   */
  const [frame, setFrame] = useState<FrameSettings>(() => {
    const stored = localStorage.getItem(FRAME_CORNER_KEY)
    return {
      enabled: localStorage.getItem(FRAME_KEY) === 'on',
      corner: CORNERS.some((entry) => entry.corner === stored)
        ? (stored as FrameCorner)
        : 'bottom-right',
      background: 'sharp',
    }
  })

  useEffect(() => {
    localStorage.setItem(FRAME_KEY, frame.enabled ? 'on' : 'off')
    localStorage.setItem(FRAME_CORNER_KEY, frame.corner)
  }, [frame])
  // True from the moment Stop is pressed until the next Start. Drives the
  // frozen REC badge, so the clock stops climbing during Export.
  const [stopping, setStopping] = useState(false)
  const stoppingRef = useRef(false)
  // Bumped on every mode click, so a slow screen refresh cannot reopen the
  // Region picker after the user chose another mode.
  const regionRequest = useRef(0)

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

  // One small stream follows the click. Frames from a stream that was just
  // stopped are ignored, so the picture cannot jump back to the old card.
  useEffect(() => {
    return window.lumen.onPreviewFrame((frame) => {
      if (frame.id !== liveTarget.current) return
      setLiveFrame(frame)
    })
  }, [])

  // Leaving the Record screen must not leave a capture running.
  useEffect(
    () => () => {
      liveTarget.current = null
      void window.lumen.endPreview().catch(() => {})
    },
    [],
  )

  // Derived, not stored: the picker only needs the two kinds separately.
  const screens = sources.filter((source) => source.kind === 'screen')
  const windows = sources.filter((source) => source.kind === 'window')

  // The Grid fills in one window still at a time. Asking for all of them at
  // once made the picker wait on a dozen separate captures. The loop is not
  // cancelled on re-render: a poll can arrive while a still is in flight, and
  // cancelling it would leave that tile blank forever.
  useEffect(() => {
    const pending = windows.filter(
      (source) =>
        source.thumbnail === '' && !requestedThumbnails.current.has(source.id),
    )
    if (pending.length === 0) return

    void (async () => {
      for (const source of pending) {
        requestedThumbnails.current.add(source.id)
        try {
          const thumbnail = await window.lumen.captureThumbnail(source.id)
          if (thumbnail === '') continue
          setSources((current) =>
            current.map((entry) =>
              entry.id === source.id ? { ...entry, thumbnail } : entry,
            ),
          )
          setPicked((current) =>
            current?.id === source.id ? { ...current, thumbnail } : current,
          )
        } catch {
          // A window that closed keeps its letter tile. That is not an error.
        }
      }
    })()
  }, [windows])

  // The clicked card gets the one live stream. If it cannot start, the still
  // stays and the recorder is unaffected.
  function watch(source: Source, nextRegion: Region | null) {
    liveTarget.current = source.id
    setLiveFrame(null)
    void window.lumen
      .beginPreview(source.id, source.name, nextRegion)
      .catch(() => {})
  }

  async function chooseMode(next: CaptureMode) {
    setError(null)
    liveTarget.current = null
    setLiveFrame(null)
    void window.lumen.endPreview().catch(() => {})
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
    setPicked(next === 'whole-screen' ? (screens[0] ?? null) : null)
    // A Region belongs to one Target, so it never follows the user to another.
    setRegion(null)
    setStatus('idle')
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
    // A ref, not state. Two fast clicks both read the same state value, so
    // only a ref stops the second Export on the same Session.
    if (stoppingRef.current) return
    stoppingRef.current = true
    // Freezes the REC number and stops the pulse. Export has not run yet, so
    // this has to be set before the await below, not after it resolves.
    setStopping(true)

    // The native file is finalized here, and the Frame and narration are
    // joined into it. The user waits rather than hunting for the pieces.
    try {
      setExporting(true)
      onExportingChange(true)

      // Keep recording for one more second. The click that stopped the
      // Session has already happened, but the frame that shows its result may
      // not have reached the encoder yet.
      await new Promise((resolve) => setTimeout(resolve, STOP_TAIL_MS))

      // The camera stops after the tail too, so both files end together.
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

      // The microphone closes after the same tail, so both files end together.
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

      // The native recorder writes the MP4 itself. Stopping it waits for the
      // file to be finalized, and adds the Frame and narration if recorded.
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
      // The backend stops the stream with the Session. This also covers a
      // failure before that point, so nothing keeps capturing.
      liveTarget.current = null
      void window.lumen.endPreview().catch(() => {})
      setExporting(false)
      onExportingChange(false)
    }
  }, [onExportingChange, onSaved])

  if (status === 'choosing-region') {
    // chooseMode only enters this status when a fresh Display exists.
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
        }}
      />
    )
  }

  if (status === 'cropping-window') {
    // Guarded by the button, which only shows once a window is picked.
    if (picked === null) return null
    return (
      <RegionSelector
        target={picked}
        onCancel={() => setStatus('idle')}
        onConfirm={(pickedRegion) => {
          // Mode stays selected-window: the Target is the Window, not a Display.
          setRegion(pickedRegion)
          setStatus('idle')
          watch(picked, pickedRegion)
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
          {windows.length === 0 ? (
            <p className="mt-2 text-sm text-neutral-500">
              {looking
                ? 'Looking for windows. macOS reports them a few at a time.'
                : 'No open windows were found.'}
            </p>
          ) : (
            <ul className="mt-3 grid grid-cols-3 gap-2 md:grid-cols-4 lg:grid-cols-5">
              {windows.map((source) => {
                const live = liveFrame?.id === source.id ? liveFrame.image : ''
                // The still is a photo. Once clicked, the card plays the small
                // stream, so a window macOS could not photograph still shows.
                const picture = live === '' ? source.thumbnail : live
                return (
                  <li key={source.id}>
                    <button
                      onClick={() => {
                        setPicked(source)
                        // The old box was drawn on another Window's photo.
                        setRegion(null)
                        watch(source, null)
                      }}
                      className={`w-full overflow-hidden rounded-md border ${
                        picked?.id === source.id
                          ? 'border-neutral-100'
                          : 'border-neutral-800 hover:border-neutral-600'
                      }`}
                    >
                      <span className="flex aspect-video items-center justify-center bg-black">
                        {picture === '' ? (
                          <span className="text-lg text-neutral-600">
                            {source.name.slice(0, 1).toUpperCase()}
                          </span>
                        ) : (
                          <img
                            src={picture}
                            alt=""
                            className="max-h-full max-w-full object-contain"
                          />
                        )}
                      </span>
                      <span className="block truncate px-2 py-1.5 text-left text-xs text-neutral-300">
                        {source.name}
                      </span>
                    </button>
                  </li>
                )
              })}
            </ul>
          )}
        </div>
      )}

      {region !== null && picked !== null && (
        <p className="mt-4 text-xs text-neutral-500">
          Region {Math.round(region.width * 100)}% × {Math.round(region.height * 100)}% of{' '}
          {picked.name}
        </p>
      )}

      <div className="mt-6 flex flex-wrap items-center gap-4 border-t border-neutral-800 pt-4">
        <label className="flex cursor-pointer items-center gap-2">
          <input
            type="checkbox"
            checked={narration}
            onChange={(event) => setNarration(event.currentTarget.checked)}
            className="h-4 w-4 accent-red-600"
          />
          <span className="text-sm text-neutral-200">Narration</span>
        </label>
        {narration && microphone !== 'granted' && (
          <span className="text-xs text-neutral-500">
            {microphone === 'not-determined' ? (
              'macOS will ask when you start.'
            ) : (
              <>
                Microphone access is off.{' '}
                <button
                  type="button"
                  onClick={() => {
                    void window.lumen.openMicrophoneSettings()
                  }}
                  className="underline hover:text-neutral-300"
                >
                  Open Settings
                </button>
              </>
            )}
          </span>
        )}
        <label className="flex cursor-pointer items-center gap-2">
          <input
            type="checkbox"
            checked={frame.enabled}
            onChange={(event) => {
              // Read now, not inside the updater. React runs that function
              // after the handler returns, when event.currentTarget is null.
              const enabled = event.currentTarget.checked
              setFrame((current) => ({ ...current, enabled }))
            }}
            className="h-4 w-4 accent-red-600"
          />
          <span className="text-sm text-neutral-200">Frame</span>
        </label>
        {frame.enabled && camera !== 'granted' && (
          <span className="text-xs text-neutral-500">
            Camera access is off.{' '}
            <button
              type="button"
              onClick={() => {
                void window.lumen.openCameraSettings()
              }}
              className="underline hover:text-neutral-300"
            >
              Open Settings
            </button>
          </span>
        )}
        {frame.enabled && (
          <div className="flex items-center gap-2">
            <span className="text-xs text-neutral-500">Corner</span>
            <div className="flex overflow-hidden rounded-md border border-neutral-700">
              {CORNERS.map((entry) => (
                <button
                  key={entry.corner}
                  type="button"
                  aria-pressed={frame.corner === entry.corner}
                  onClick={() =>
                    setFrame((current) => ({ ...current, corner: entry.corner }))
                  }
                  className={`px-2 py-1 text-xs ${
                    frame.corner === entry.corner
                      ? 'bg-neutral-100 font-medium text-neutral-900'
                      : 'text-neutral-300 hover:bg-neutral-800'
                  }`}
                >
                  {entry.label}
                </button>
              ))}
            </div>
          </div>
        )}
      </div>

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

/** The REC badge is never optional and is never hidden. See library.md. */
function RecordingControls({
  source,
  region,
  preview,
  cameraStream,
  frame,
  folder,
  exporting,
  stopping,
  progress,
  onStop,
}: {
  source: Source
  region: Region | null
  preview: string
  cameraStream: MediaStream | null
  frame: FrameSettings
  folder: string | null
  exporting: boolean
  stopping: boolean
  progress: number
  onStop: (seconds: number) => Promise<void>
}) {
  const [elapsed, setElapsed] = useState(0)
  const clock = useRef<ReturnType<typeof setInterval> | null>(null)

  useEffect(() => {
    clock.current = setInterval(() => setElapsed((s) => s + 1), 1000)
    return () => {
      if (clock.current !== null) clearInterval(clock.current)
      clock.current = null
    }
  }, [])

  // Stop freezes the badge immediately. The number is left alone, because it
  // is the real length of the Recording and saving still needs it.
  useEffect(() => {
    if (!stopping) return
    if (clock.current !== null) clearInterval(clock.current)
    clock.current = null
  }, [stopping])

  return (
    <div className="p-8">
      <div className="flex items-center gap-3">
        <span
          className={`flex items-center gap-2 rounded-full px-3 py-1.5 text-sm font-medium text-white ${
            stopping ? 'bg-neutral-700' : 'bg-red-600'
          }`}
        >
          <span
            className={`h-2 w-2 rounded-full bg-white ${stopping ? '' : 'animate-pulse'}`}
          />
          REC {String(Math.floor(elapsed / 60)).padStart(2, '0')}:
          {String(elapsed % 60).padStart(2, '0')}
        </span>
        <button
          onClick={() => void onStop(elapsed)}
          disabled={exporting}
          className="rounded-md bg-neutral-100 px-4 py-2 text-sm font-medium text-neutral-900 disabled:bg-neutral-800 disabled:text-neutral-500"
        >
          {exporting ? 'Saving...' : 'Stop'}
        </button>
        {exporting && (
          <span className="flex items-center gap-2 text-sm text-neutral-400">
            <span className="h-1.5 w-32 overflow-hidden rounded-full bg-neutral-800">
              <span
                className="block h-full bg-neutral-200"
                style={{ width: `${Math.round(progress * 100)}%` }}
              />
            </span>
            {Math.round(progress * 100)}%
          </span>
        )}
        <span className="text-sm text-neutral-500">
          {region === null ? source.name : 'Region'}
        </span>
      </div>

      <div className="mt-6 max-w-3xl overflow-hidden rounded-lg border border-neutral-800 bg-black">
        {preview === '' ? (
          <p className="p-8 text-sm text-neutral-500">Capturing {source.name}</p>
        ) : (
          <div className="relative mx-auto block w-fit">
            <img
              src={preview}
              alt=""
              className="block max-h-[70vh] max-w-full"
            />
            {cameraStream !== null && (
              <FramePreview
                stream={cameraStream}
                frame={frame}
                source={source}
                region={region}
              />
            )}
          </div>
        )}
      </div>

      {folder !== null && <p className="mt-4 text-xs text-neutral-600">Saving to {folder}</p>}
    </div>
  )
}

/** The Frame as it will be drawn: a circle in the chosen corner. */
function FramePreview({
  stream,
  frame,
  source,
  region,
}: {
  stream: MediaStream
  frame: FrameSettings
  source: Source
  region: Region | null
}) {
  const video = useRef<HTMLVideoElement | null>(null)

  useEffect(() => {
    const element = video.current
    if (element === null) return
    element.srcObject = stream
    void element.play().catch(() => {})
    return () => {
      element.srcObject = null
    }
  }, [stream])

  // The Frame covers a fifth of the shorter side and sits four percent in.
  // Width and height percentages resolve against different sides, so the
  // square uses aspect-ratio and each axis gets its own inset.
  const width = (source.pixelWidth ?? 16) * (region?.width ?? 1)
  const height = (source.pixelHeight ?? 9) * (region?.height ?? 1)
  const aspect = width / Math.max(height, 1)
  const longer = Math.max(aspect, 1)
  const circle = 20 / longer
  const horizontal = 4 / longer
  const vertical = 4 * Math.min(aspect, 1)
  const left = frame.corner === 'top-left' || frame.corner === 'bottom-left'
  const top = frame.corner === 'top-left' || frame.corner === 'top-right'

  return (
    <video
      ref={video}
      autoPlay
      muted
      playsInline
      className="absolute rounded-full bg-black object-cover ring-2 ring-neutral-950"
      style={{
        width: `${circle}%`,
        aspectRatio: '1',
        ...(left ? { left: `${horizontal}%` } : { right: `${horizontal}%` }),
        ...(top ? { top: `${vertical}%` } : { bottom: `${vertical}%` }),
      }}
    />
  )
}
