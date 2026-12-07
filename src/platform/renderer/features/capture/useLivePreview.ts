/**
 * The small live stream that follows the clicked Window card.
 * One stream at a time: a new pick stops the old one.
 */

import { useEffect, useRef, useState } from 'react'
import type { Region } from '@lumen/modules/capture/types'

export interface LiveFrame {
  id: string
  image: string
}

export function useLivePreview() {
  const [liveFrame, setLiveFrame] = useState<LiveFrame | null>(null)
  const liveTarget = useRef<string | null>(null)

  useEffect(() => {
    return window.lumen.onPreviewFrame((frame) => {
      if (frame.id !== liveTarget.current) return
      setLiveFrame(frame)
    })
  }, [])

  const watch = (sourceId: string, sourceName: string, region: Region | null) => {
    liveTarget.current = sourceId
    setLiveFrame(null)
    void window.lumen.beginPreview(sourceId, sourceName, region).catch(() => {})
  }

  const stop = () => {
    liveTarget.current = null
    void window.lumen.endPreview().catch(() => {})
  }

  return { liveFrame, watch, stop }
}