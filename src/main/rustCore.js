'use strict';
const path = require('node:path');
const root = path.resolve(__dirname,'../..');
const base = path.basename(root) === 'app.asar' ? path.dirname(root) : path.join(root,'out');
const native = require(path.join(base,'native','sproutg.node'));
const version = native.version();
if (version !== require('../../package.json').version) throw Error('SproutG Rust core version mismatch');

function run(operation,data) {
  return JSON.parse(native.execute(operation,JSON.stringify(data ?? null)));
}
module.exports = Object.freeze({run,version,checksum:native.checksum,commit:native.commit});
