/**
 * The root screen: pick a source and record, or open the Library.
 *
 * How a screen looks is design.md. How the React works is react.md.
 */

import { useCallback, useEffect, useState } from 'react'
import type { PermissionReport } from '@lumen/modules/capture/types'
import { SourcePicker } from './features/capture/SourcePicker'
import { RecordingList } from './features/library/RecordingList'

type View = 'record' | 'library'

export function App() {
  const [permissions, setPermissions] = useState<PermissionReport | null>(null)
  const [view, setView] = useState<View>('record')
  // Bumped when a Save finishes, so the Library reloads even while it is open.
  const [libraryVersion, setLibraryVersion] = useState(0)
  // Owned here, not in SourcePicker. Switching screens must not hide a Save.
  const [exporting, setExporting] = useState(false)
  const [exportProgress, setExportProgress] = useState(0)
  const [asking, setAsking] = useState(false)
  // Asking macOS twice reopens its prompt even when the toggle is already on.
  const [askedScreen, setAskedScreen] = useState(
    () => localStorage.getItem('lumen.screenPermissionAsked') === 'true',
  )

  const readPermissions = useCallback(() => {
    void window.lumen.getPermissions().then(setPermissions)
  }, [])

  const markSaved = useCallback(() => {
    setLibraryVersion((version) => version + 1)
  }, [])

  const markExporting = useCallback((active: boolean) => {
    setExporting(active)
    if (active) setExportProgress(0)
  }, [])

  useEffect(readPermissions, [readPermissions])
  // Microphone access is granted in System Settings while the app is open, and
  // focus is the only signal that the user has come back from it.
  useEffect(() => {
    const onFocus = () => readPermissions()
    window.addEventListener('focus', onFocus)
    return () => window.removeEventListener('focus', onFocus)
  }, [readPermissions])
  // The host returns its unsubscribe, so the listener goes with the screen.
  useEffect(() => window.lumen.onExportProgress(setExportProgress), [])

  if (permissions === null) {
    return <p className="p-8 text-neutral-500">Checking permissions...</p>
  }

  if (permissions.screen !== 'granted') {
    return (
      <div className="p-8">
        <h1 className="text-lg font-medium">Screen recording access is required</h1>
        <p className="mt-2 max-w-prose text-neutral-400">
          {askedScreen
            ? 'Lumen is already in the Screen Recording list. Turn it on. If it is already on, turn it off and back on.'
            : 'macOS will not let Lumen capture anything without it. Add Lumen to the Screen Recording list and turn it on.'}
        </p>
        <p className="mt-3 max-w-prose text-sm text-neutral-500">
          Then quit Lumen and open it again. macOS applies the change only after a
          restart.
        </p>
        <div className="mt-4 flex gap-2">
          {!askedScreen && (
            <button
              disabled={asking}
              onClick={() => {
                // One request adds Lumen to the list. Never call it again: on a
                // stale grant it reopens the macOS prompt even though the
                // toggle is already on.
                setAsking(true)
                localStorage.setItem('lumen.screenPermissionAsked', 'true')
                void window.lumen
                  .requestScreenPermission()
                  .then(() => {
                    setAskedScreen(true)
                    readPermissions()
                  })
                  .finally(() => setAsking(false))
              }}
              className="rounded-md bg-neutral-100 px-3 py-1.5 text-sm font-medium text-neutral-900 disabled:opacity-50"
            >
              {asking ? 'Waiting for macOS...' : 'Allow Screen Recording'}
            </button>
          )}
          <button
            onClick={() => {
              void window.lumen.openScreenRecordingSettings()
              readPermissions()
            }}
            className={
              askedScreen
                ? 'rounded-md bg-neutral-100 px-3 py-1.5 text-sm font-medium text-neutral-900'
                : 'rounded-md px-3 py-1.5 text-sm text-neutral-400 hover:text-neutral-200'
            }
          >
            Open System Settings
          </button>
          <button
            onClick={() => readPermissions()}
            className="rounded-md px-3 py-1.5 text-sm text-neutral-400 hover:text-neutral-200"
          >
            Check again
          </button>
          <button
            onClick={() => void window.lumen.quit()}
            className="rounded-md px-3 py-1.5 text-sm text-neutral-400 hover:text-neutral-200"
          >
            Quit Lumen
          </button>
        </div>
      </div>
    )
  }

  return (
    <>
      <nav className="flex gap-1 border-b border-neutral-800 px-8 py-2">
        <button
          onClick={() => setView('record')}
          className={`rounded-md px-3 py-1.5 text-sm ${
            view === 'record'
              ? 'bg-neutral-800 text-neutral-100'
              : 'text-neutral-500 hover:text-neutral-300'
          }`}
        >
          Record
        </button>
        <button
          onClick={() => setView('library')}
          className={`rounded-md px-3 py-1.5 text-sm ${
            view === 'library'
              ? 'bg-neutral-800 text-neutral-100'
              : 'text-neutral-500 hover:text-neutral-300'
          }`}
        >
          Library
        </button>
        {exporting && (
          <span className="ml-auto flex items-center gap-2 text-xs text-neutral-400">
            <span className="h-1.5 w-24 overflow-hidden rounded-full bg-neutral-800">
              <span
                className="block h-full bg-neutral-200"
                style={{ width: `${Math.round(exportProgress * 100)}%` }}
              />
            </span>
            Saving {Math.round(exportProgress * 100)}%
          </span>
        )}
      </nav>
      {/* Both screens stay mounted. A Save belongs to the app, not to the
          visible screen, so switching to the Library must not drop it. */}
      <div className={view === 'record' ? '' : 'hidden'}>
        <SourcePicker
          progress={exportProgress}
          microphone={permissions.microphone}
          camera={permissions.camera}
          onExportingChange={markExporting}
          onSaved={markSaved}
        />
      </div>
      <div className={view === 'library' ? '' : 'hidden'}>
        <RecordingList
          active={view === 'library'}
          refreshKey={libraryVersion}
          onBack={() => setView('record')}
        />
      </div>
    </>
  )
}