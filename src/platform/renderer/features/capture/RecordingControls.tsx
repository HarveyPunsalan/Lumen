/**
 * The REC badge and Stop button. The clock freezes on Stop; the number
 * keeps the real length so saving still has it. Export progress lives here.
 */

import { useEffect, useRef, useState } from 'react'
import type { Source, Region } from '@lumen/modules/capture/types'
import type { FrameSettings } from '@lumen/modules/frame/types'
import { FramePreview } from './FramePreview'

interface RecordingControlsProps {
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
}

export function RecordingControls({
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
}: RecordingControlsProps) {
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
          <>
            {!exporting && (
              <p className="border-b border-neutral-800 px-4 py-2 text-xs text-neutral-500">
                Preview is paused while recording. The video is still being captured.
              </p>
            )}
            <div className="relative mx-auto block w-fit">
              <img
                src={preview}
                alt=""
                className="block max-h-[70vh] max-w-full"
              />
              {cameraStream !== null && frame.enabled && (
                <FramePreview
                  stream={cameraStream}
                  frame={frame}
                  source={source}
                  region={region}
                />
              )}
            </div>
          </>
        )}
      </div>

      {folder !== null && <p className="mt-4 text-xs text-neutral-600">Saving to {folder}</p>}
    </div>
  )
}