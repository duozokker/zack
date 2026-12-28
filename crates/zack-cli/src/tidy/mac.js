// What only macOS can tell or do about apps. `tidy.rs` runs it with `osascript -l JavaScript` and a
// verb. It answers in JSON.
ObjC.import('AppKit')
const js = ObjC.deepUnwrap
const url = path => $.NSURL.fileURLWithPath(path)
const list = array => js(array) || []

const verbs = {
  // Apps that the system starts for this identifier, wherever they are.
  known(id) {
    const all = $.NSWorkspace.sharedWorkspace.URLsForApplicationsWithBundleIdentifier(id)
    return list(all.valueForKey('path'))
  },
  // Which of these the person allowed before. Anything but a clear yes is a no, so nobody is asked.
  allowed(...services) {
    const tcc = $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/TCC.framework')
    if (!tcc.load) return services.map(() => false)
    ObjC.bindFunction('TCCAccessPreflight', ['int', ['id', 'id']])
    return services.map(s => $.TCCAccessPreflight($(s), $()) === 0)
  },
  // Like Cmd Q. The app may say no.
  quit(...pids) {
    return pids.map(pid => {
      const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(pid))
      return app.isNil() || Boolean(app.terminate)
    })
  },
  trash(path) {
    const [to, why] = [Ref(), Ref()]
    const files = $.NSFileManager.defaultManager
    if (files.trashItemAtURLResultingItemURLError(url(path), to, why)) return { to: js(to[0].path) }
    return { code: Number(why[0].code), why: js(why[0].localizedDescription) }
  },
  // Dock entries of the old apps become one of the app that stays, in the place of the first.
  dock(stays, ...gone) {
    const dock = $.NSUserDefaults.alloc.initWithSuiteName('com.apple.dock')
    const now = dock.arrayForKey('persistent-apps')
    if (now.isNil()) return 0
    const next = $.NSMutableArray.array
    let [changed, there] = [0, false]
    for (let i = 0; i < now.count; i++) {
      const tile = now.objectAtIndex(i)
      const link = tile.valueForKeyPath('tile-data.file-data._CFURLString')
      const to = link.isNil() ? '' : js(link)
      const at = to.startsWith('file:') ? js($.NSURL.URLWithString(to).path) : to
      const old = gone.includes(at)
      if (!old && at !== stays) next.addObject(tile)
      else if (there) changed++
      else {
        there = true
        if (old) changed++
        const link = { _CFURLString: js(url(stays).absoluteString), _CFURLStringType: 15 }
        next.addObject(old ? $({ 'tile-data': { 'file-data': link, 'file-label': 'Zack' }, 'tile-type': 'file-tile' }) : tile)
      }
    }
    if (changed) {
      dock.setObjectForKey(next, 'persistent-apps')
      dock.synchronize
    }
    return changed
  },
}
function run([verb, ...args]) {
  return JSON.stringify(verbs[verb](...args))
}
