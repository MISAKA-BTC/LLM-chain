// Shared by the wallet and explorer, each shipped as an independent static site.
// The configured node verifies BFT approval and the image digest at selectedTip.
(function (root) {
  'use strict';

  const hash = s => typeof s === 'string' && /^[0-9a-f]{128}$/.test(s) && !/^0+$/.test(s);
  const u64 = s => typeof s === 'string' && /^(0|[1-9][0-9]{0,19})$/.test(s) && BigInt(s) < (1n << 64n);
  const text = (s, limit) => typeof s === 'string' && s.trim() === s && !s.includes('://')
    && new TextEncoder().encode(s).length <= limit
    && !/[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/u.test(s);
  const maxBytes = 128 * 1024;

  function parse(reply, modelId, parent) {
    if (!hash(modelId) || !hash(parent) || reply?.available !== true || reply.found !== true
        || typeof reply.viewJson !== 'string' || reply.viewJson.length > 192 * 1024) return null;
    const now = Number.isSafeInteger(reply.nowDaa) ? String(reply.nowDaa) : reply.nowDaa;
    const row = JSON.parse(reply.viewJson);
    if (row?.version !== 1 || row.verified !== true || row.modelId !== modelId || row.selectedTip !== parent
        || !u64(row.revision) || row.revision === '0' || !u64(now) || !u64(row.validFromDaa) || !u64(row.expiresAtDaa)
        || BigInt(now) < BigInt(row.validFromDaa) || BigInt(now) >= BigInt(row.expiresAtDaa)
        || !text(row.name, 96) || !row.name || typeof row.symbol !== 'string' || !/^[A-Z0-9]{1,16}$/.test(row.symbol)
        || !text(row.description, 512) || !hash(row.imageSha3_512) || row.imageMime !== 'image/png'
        || typeof row.imageBase64 !== 'string' || row.imageBase64.length > 4 * Math.ceil(maxBytes / 3)) return null;
    const raw = atob(row.imageBase64);
    if (raw.length < 45 || raw.length > maxBytes || btoa(raw) !== row.imageBase64
        || !raw.startsWith('\x89PNG\r\n\x1a\n\0\0\0\rIHDR') || !raw.endsWith('\0\0\0\0IEND\xaeB\x60\x82')) return null;
    const bytes = Uint8Array.from(raw, c => c.charCodeAt(0));
    const header = new DataView(bytes.buffer);
    const width = header.getUint32(16), height = header.getUint32(20);
    if (!width || width > 512 || !height || height > 512) return null;
    if (bytes[24] !== 8 || ![0, 2, 4, 6].includes(bytes[25]) || bytes[26] || bytes[27] || bytes[28]) return null;
    // Only static, unprofiled PNG streams accepted by the node.
    let offset = 33;
    while (offset + 12 < raw.length) {
      if (!raw.startsWith('IDAT', offset + 4)) return null;
      offset += 12 + header.getUint32(offset);
    }
    if (offset === 33 || offset !== raw.length - 12) return null;
    return { row, bytes, width, height };
  }

  // Never set src, insert HTML, follow a metadata URI or request remote assets.
  // A failed/obsolete read leaves the existing balance or class label intact.
  async function show(slot, rpc, modelId, parent, current, compact = false) {
    if (!slot?.isConnected || !current() || !hash(modelId) || !hash(parent)) return false;
    let bitmap;
    try {
      const reply = await rpc('getPalwFenceSchedule', { view: 'model-nft-metadata', key: modelId });
      if (!slot.isConnected || !current()) return false;
      const data = parse(reply, modelId, parent);
      if (!data) return false;
      const { row, bytes, width, height } = data;
      if (typeof root.sha3_512 === 'function' && root.sha3_512(bytes) !== row.imageSha3_512) return false;
      bitmap = await root.createImageBitmap(new Blob([bytes], { type: 'image/png' }));
      if (!slot.isConnected || !current() || bitmap.width !== width || bitmap.height !== height) return false;
      const el = tag => slot.ownerDocument.createElement(tag);
      const card = el('span'), image = el('canvas'), body = el('span');
      const edge = compact ? '48px' : '88px';
      Object.assign(card.style, { display: 'flex', gap: '12px', alignItems: 'center', margin: compact ? '0 0 8px' : '14px 0' });
      Object.assign(image.style, { width: edge, height: edge, flex: 'none', objectFit: 'contain', borderRadius: '10px' });
      image.width = width;
      image.height = height;
      image.setAttribute('role', 'img');
      image.setAttribute('aria-label', row.name + ' model artwork');
      image.getContext('2d').drawImage(bitmap, 0, 0);
      Object.assign(body.style, { minWidth: '0', overflowWrap: 'anywhere' });
      function line(tag, value) {
        const field = el(tag);
        field.dir = 'auto';
        field.textContent = value;
        field.style.display = 'block';
        body.append(field);
      }
      line('strong', row.name + ' · ' + row.symbol);
      if (!compact && row.description) line('span', row.description);
      line('small', 'BFT-approved model NFT · revision ' + row.revision);
      card.append(image, body);
      slot.replaceChildren(card);
      return true;
    } catch {
      return false;
    } finally {
      bitmap?.close();
    }
  }

  if (typeof module !== 'undefined' && module.exports) module.exports = { show };
  else root.MisakaModelNft = { show };
})(globalThis);
