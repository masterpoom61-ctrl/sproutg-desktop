'use strict';

// Standalone helpers for the legacy desktop protocol compatibility tests.
const MAX_INFLIGHT = 6;

function normalizedEndpoint(value) {
  const raw = String(value || '').trim();
  if (!raw) return '';
  try {
    const url = new URL(raw);
    url.hash = '';
    url.search = '';
    return url.toString().replace(/\/+$/, '');
  } catch (_error) {
    return raw.replace(/\/+$/, '');
  }
}

function parseVersion(value) {
  const match = String(value || '').match(/(\d+)\.(\d+)\.(\d+)/);
  return match ? match.slice(1).map(Number) : null;
}

function versionAtLeast(value, wanted) {
  const left = parseVersion(value);
  const right = parseVersion(wanted);
  if (!left || !right) return false;
  for (let index = 0; index < 3; index += 1) {
    if (left[index] !== right[index]) return left[index] > right[index];
  }
  return true;
}

module.exports = { MAX_INFLIGHT, normalizedEndpoint, versionAtLeast };
