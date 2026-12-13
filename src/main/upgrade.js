'use strict';
const fs = require('node:fs');
const path = require('node:path');
const {createRollbackBackup} = require('./rollbackBackup');

// Run after winning the single-instance lock, before opening electron-store
// or letting any renderer change the previous release's drafts. Both versions
// use the same schema and storage paths. Never replay or re-key writes here.
function preservePreV3(userData, version) {
  const marker = path.join(userData,'upgrade-v3.json');
  if (fs.existsSync(marker)) return null;
  const storePath = path.join(userData,'sproutg-desktop.json');
  const existing = [storePath,'sproutg.config.json','sproutg-pending-writes.wal.json',
    'sproutg-pending-writes.wal.json.bak','Local Storage',path.join('Partitions','sproutg','Local Storage')]
    .some(name=>fs.existsSync(path.resolve(userData,name)));
  const backup = existing ? createRollbackBackup({
    userData,storePath,fromVersion:'pre-3.0',targetVersion:version
  }) : null;
  fs.mkdirSync(userData,{recursive:true});
  const temp = marker+'.'+process.pid+'.tmp';
  try {
    fs.writeFileSync(temp,JSON.stringify({version,backup:backup && path.relative(userData,backup)}),
      {flag:'wx',flush:true});
    fs.renameSync(temp,marker);
  } finally {
    fs.rmSync(temp,{force:true});
  }
  return backup;
}
module.exports = {preservePreV3};
