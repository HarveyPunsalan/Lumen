/**
 * The row of toggles: Narration, Frame, Corner. The chosen values are
 * remembered in localStorage so the user sets them once.
 */

import type { FrameCorner, FrameSettings } from '@lumen/modules/frame/types'
import type { PermissionState } from '@lumen/modules/capture/types'

const CORNERS: ReadonlyArray<{ corner: FrameCorner; label: string }> = [
  { corner: 'top-left', label: 'Top left' },
  { corner: 'top-right', label: 'Top right' },
  { corner: 'bottom-left', label: 'Bottom left' },
  { corner: 'bottom-right', label: 'Bottom right' },
]

interface CaptureSettingsProps {
  narration: boolean
  setNarration: (on: boolean) => void
  frame: FrameSettings
  setFrame: React.Dispatch<React.SetStateAction<FrameSettings>>
  microphone: PermissionState
  camera: PermissionState
}

export function CaptureSettings({
  narration,
  setNarration,
  frame,
  setFrame,
  microphone,
  camera,
}: CaptureSettingsProps) {
  return (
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
  )
}