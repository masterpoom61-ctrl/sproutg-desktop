const { contextBridge, ipcRenderer } = require('electron');
contextBridge.exposeInMainWorld('sproutgPack', {
  getSettings: () => ipcRenderer.invoke('sproutg:get-settings'),
  state: () => ipcRenderer.invoke('sproutg:bridge-state'),
  cache: (request, scope) => ipcRenderer.invoke('sproutg:pack-cache', request, scope),
  api: (action, data, scope) => ipcRenderer.invoke('sproutg:pack-api', action, data, scope),
  proxy: (value) => ipcRenderer.invoke('sproutg:pack-proxy', value),
  copy: (value) => ipcRenderer.invoke('sproutg:pack-copy', value),
  close: () => ipcRenderer.invoke('sproutg:close-pack-window'),
  onSettings: fn => ipcRenderer.on('sproutg:apply-settings', (_, value) => fn(value)),
  onState: fn => ipcRenderer.on('sproutg:bridge-state', (_, value) => fn(value)),
  onClose: fn => ipcRenderer.on('sproutg:native-close-request', fn),
  onBarrier: fn => ipcRenderer.on('sproutg:prepare-write-barrier', (_, value) => fn(value)),
  barrierResult: result => ipcRenderer.send('sproutg:write-barrier-result', result),
  onRelease: fn => ipcRenderer.on('sproutg:release-write-barrier', fn)
});
