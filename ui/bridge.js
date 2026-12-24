// The only boundary between the local page and the native application.
(() => {
  const {core, event} = window.__TAURI__;
  const windows = navigator.userAgent.includes('Windows');
  const scheme = windows ? 'http://lumina.localhost/' : 'lumina://localhost/';
  const call = (op, ...args) => core.invoke('request', {op, args});
  const direct = (op) => (...args) => call(op, ...args);
  const sep = windows ? '\\' : '/';
  const join = (dir, name) => dir.endsWith(sep) ? dir + name : dir + sep + name;
  const url = (role, item) => scheme + role + '?path=' + encodeURIComponent(item.path)
    + (item.version ? '&v=' + item.version : '');

  // URLs for tens of thousands of off-screen files would dwarf the file list.
  class Entry {
    get url() {return this.kind === 'directory' ? null : url('asset', this);}
    get thumbnailUrl() {return ['image','video','audio'].includes(this.kind) ? url('thumb', this) : null;}
    get previewUrl() {return this.kind === 'video' ? url('preview', this) : null;}
  }
  function entry(fields) {
    const {url,thumbnailUrl,previewUrl,...data} = fields;
    return Object.assign(new Entry(), data);
  }
  const inFlight = new Map();
  function listing(directory, recursive) {
    const key = Number(recursive) + ':' + directory;
    if (inFlight.has(key)) return inFlight.get(key);
    const promise = core.invoke('scan', {directory, recursive}).then(bytes => {
      const rows = JSON.parse(new TextDecoder().decode(bytes));
      return rows.map(([name, relative, kind, version]) => {
        const parent = relative ? join(directory, relative) : directory;
        const item = new Entry();
        item.name = name;
        item.path = join(parent, name);
        item.directory = parent;
        item.relativeDirectory = relative || '.';
        item.kind = kind;
        item.version = version;
        return item;
      });
    }).finally(() => inFlight.delete(key));
    inFlight.set(key, promise);
    return promise;
  }

  let dragResult;
  let save = Promise.resolve();
  window.lumina = Object.freeze({
    platform: windows ? 'win32' : 'linux', entry,
    chooseFolder: direct('choose'), getRoots: direct('roots'), getSession: direct('session'),
    saveSession(snapshot) {
      save = save.catch(() => {}).then(() => call('save_session', snapshot));
      save.catch(e => console.warn('Сессия', e));
      return save;
    },
    detachRoot: direct('detach'), trashRoot: direct('trash_root'),
    getChildren: directory => listing(directory, false),
    getMedia: async (directory, recursive) => {
      const all = await listing(directory, recursive);
      return recursive ? all : all.filter(x => x.kind !== 'directory');
    },
    getItemInfo: direct('info'), moveToTrash: direct('trash'),
    revealItem: direct('reveal'), openItem: direct('open'),
    moveItem: async (...args) => {
      const result = await call('move', ...args);
      result.item = entry(result.item);
      return result;
    },
    importExternalFiles: direct('import'), renameItem: direct('rename'),
    createFolder: direct('mkdir'), copyItems: direct('copy'), pasteItems: direct('paste'),
    createBoard: async (...args) => entry(await call('create_board', ...args)),
    readBoard: async path => {
      const result = await call('read_board', path);
      for (const [id, file] of Object.entries(result.attachments)) {
        if (!file.error) result.attachments[id] = entry(file);
      }
      return result;
    },
    writeBoard: direct('write_board'),
    attachBoardFiles: async (...args) => (await call('attach', ...args))
      .map(({path,item}) => ({path,item:entry(item)})),
    readTextFile: direct('read_text'), writeTextFile: direct('write_text'),
    onFilesystemChanged: callback => event.listen('disk-change', e => callback(e.payload)),
    onHover: callback => event.listen('native-hover', e => callback(e.payload)),
    onDrop: callback => event.listen('native-drop', e => callback(e.payload)),
    onExternalDragEnded: callback => {dragResult = callback;},
    startExternalDrag: paths => call('drag', paths).then(dragResult, error => dragResult({
      items:paths.map(path => ({path,sourceExists:true,error}))
    })),
    exit: async () => {await save.catch(() => {}); await call('exit');}
  });
})();

