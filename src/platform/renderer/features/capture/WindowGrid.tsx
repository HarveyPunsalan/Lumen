/**
 * The grid of Window tiles. Each tile shows a still, and the clicked tile
 * gets the small live stream.
 */

import { useEffect, useRef } from 'react'
import type { Source } from '@lumen/modules/capture/types'

interface WindowGridProps {
  windows: Source[]
  picked: Source | null
  looking: boolean
  liveFrame: { id: string; image: string } | null
  onSelect: (source: Source) => void
  onWatch: (source: Source) => void
  onThumbnail: (source: Source, thumbnail: string) => void
}

export function WindowGrid({
  windows,
  picked,
  looking,
  liveFrame,
  onSelect,
  onWatch,
  onThumbnail,
}: WindowGridProps) {
  const requestedThumbnails = useRef(new Set<string>())
  // The parent recreates this handler every render, so keep the latest one in
  // a ref; the fetch loop must not restart when an unrelated state changes.
  const receiveThumbnail = useRef(onThumbnail)
  receiveThumbnail.current = onThumbnail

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
          receiveThumbnail.current(source, thumbnail)
        } catch {
          // A window that closed keeps its letter tile. That is not an error.
        }
      }
    })()
  }, [windows])

  if (windows.length === 0) {
    return (
      <p className="mt-2 text-sm text-neutral-500">
        {looking
          ? 'Looking for windows. macOS reports them a few at a time.'
          : 'No open windows were found.'}
      </p>
    )
  }

  return (
    <ul className="mt-3 grid grid-cols-3 gap-2 md:grid-cols-4 lg:grid-cols-5">
      {windows.map((source) => {
        const live = liveFrame?.id === source.id ? liveFrame.image : ''
        const picture = live === '' ? source.thumbnail : live
        return (
          <li key={source.id}>
            <button
              onClick={() => {
                onSelect(source)
                onWatch(source)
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
  )
}