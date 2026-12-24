const { contextBridge, ipcRenderer, webUtils } = require('electron');

contextBridge.exposeInMainWorld('lumina', {
  platform: process.platform,
  chooseFolder: () => ipcRenderer.invoke('folder:choose'),
  getRoots: () => ipcRenderer.invoke('root:list'),
  getSession: () => ipcRenderer.invoke('session:get'),
  saveSession: (session) => ipcRenderer.send('session:save', session),
  setPreviewShortcutEnabled: (enabled) => ipcRenderer.send('preview:shortcut-state', enabled),
  onPreviewPlaybackToggle: (callback) => {
    const listener = () => callback();
    ipcRenderer.on('preview:toggle-playback', listener);
    return () => ipcRenderer.removeListener('preview:toggle-playback', listener);
  },
  detachRoot: (rootPath) => ipcRenderer.invoke('root:detach', rootPath),
  trashRoot: (rootPath) => ipcRenderer.invoke('root:trash', rootPath),
  getChildren: (directoryPath) => ipcRenderer.invoke('folder:children', directoryPath),
  getMedia: (directoryPath, recursive) => ipcRenderer.invoke('folder:media', directoryPath, recursive),
  prepareMedia: (items, requestId, previewDuration, previewQuality) => ipcRenderer.invoke('folder:prepare', items, requestId, previewDuration, previewQuality),
  getItemInfo: (itemPath) => ipcRenderer.invoke('item:info', itemPath),
  moveToTrash: (itemPath) => ipcRenderer.invoke('item:trash', itemPath),
  revealItem: (itemPath) => ipcRenderer.invoke('item:reveal', itemPath),
  openItem: (itemPath) => ipcRenderer.invoke('item:open-default', itemPath),
  moveItem: (itemPath, destinationPath, viewDirectoryPath) => ipcRenderer.invoke('item:move', itemPath, destinationPath, viewDirectoryPath),
  getDroppedFilePath: (file) => webUtils.getPathForFile(file),
  importExternalFiles: (sourcePaths, destinationPath) => ipcRenderer.invoke('item:import-external', sourcePaths, destinationPath),
  renameItem: (itemPath, newName) => ipcRenderer.invoke('item:rename', itemPath, newName),
  createFolder: (directoryPath, folderName) => ipcRenderer.invoke('folder:create', directoryPath, folderName),
  copyItems: (paths) => ipcRenderer.invoke('item:copy', paths),
  pasteItems: (directoryPath) => ipcRenderer.invoke('item:paste', directoryPath),
  createBoard: (directoryPath, name, initialData) => ipcRenderer.invoke('board:create', directoryPath, name, initialData),
  readBoard: (itemPath) => ipcRenderer.invoke('board:read', itemPath),
  writeBoard: (itemPath, data, modifiedAt) => ipcRenderer.invoke('board:write', itemPath, data, modifiedAt),
  attachBoardFiles: (itemPath, paths) => ipcRenderer.invoke('board:attach', itemPath, paths),
  readTextFile: (itemPath) => ipcRenderer.invoke('text:read', itemPath),
  writeTextFile: (itemPath, content) => ipcRenderer.invoke('text:write', itemPath, content),
  startExternalDrag: (itemPaths) => ipcRenderer.send('item:start-external-drag', itemPaths),
  cancelExternalDrag: () => ipcRenderer.send('item:cancel-external-drag'),
  onExternalDragEnded: (callback) => {
    const listener = (_event, result) => callback(result);
    ipcRenderer.on('item:external-drag-ended', listener);
    return () => ipcRenderer.removeListener('item:external-drag-ended', listener);
  },
  onFilesystemChanged: (callback) => {
    const listener = () => callback();
    ipcRenderer.on('filesystem:changed', listener);
    return () => ipcRenderer.removeListener('filesystem:changed', listener);
  },
  onPrepareProgress: (callback) => {
    const listener = (_event, progress) => callback(progress);
    ipcRenderer.on('folder:prepare-progress', listener);
    return () => ipcRenderer.removeListener('folder:prepare-progress', listener);
  }
});
