/**
 * The Frame as it will be drawn: a circle in the chosen corner.
 * Uses the Source's pixel dimensions and the Region fractions.
 */

import { useEffect, useRef } from 'react'
import type { Source, Region } from '@lumen/modules/capture/types'
import type { FrameSettings } from '@lumen/modules/frame/types'

interface FramePreviewProps {
  stream: MediaStream
  frame: FrameSettings
  source: Source
  region: Region | null
}

export function FramePreview({
  stream,
  frame,
  source,
  region,
}: FramePreviewProps) {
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