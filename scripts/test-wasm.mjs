import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import init, * as dcc from '../target/browser/dcc.js';
const read = (name) => readFileSync(new URL('../' + name, import.meta.url));
await init({ module_or_path: read('target/browser/dcc_bg.wasm') });
const input = read('tests/fixtures/certificate.xml').toString('utf8');
assert.equal(dcc.schemaVersion(), '3.4.0-rc.4');
dcc.validateXml(input);
assert.equal(dcc.xmlSignatureCount(input), 0);
assert.equal(dcc.xmlSignatureCount(input.replace('<customer>', '<customer><!-- <ds:Signature/> -->')), 0);
assert.throws(() => dcc.validateXml('<other/>'));
assert.throws(() => dcc.validateXml(input.replace('3.4.0-rc.4', '3.3.0')));
assert.ok(JSON.parse(dcc.validateSchematron(input)).findings.some((f) => f.id === 'LANG-UNKNOWN'));
const bytes = dcc.encodeMcbor(input);
assert.equal(dcc.decodeMcbor(bytes), dcc.canonicalXml(input));
assert.throws(() => dcc.decodeMcbor(bytes.slice(0, -1)));
const signer = new dcc.Signer('ed25519');
const key = new dcc.TrustedKey('ed25519', signer.spki());
try {
    const xml = signer.signXml(input);
    assert.equal(dcc.xmlSignatureCount(xml), 1);
    assert.equal(JSON.parse(key.verifyXml(xml)).authenticated, true);
    assert.equal(JSON.parse(dcc.verifyXml(xml)).authenticated, false);
    const signed = signer.signCose(bytes, [1]);
    assert.deepEqual(key.openCose(signed, [1]), bytes);
    assert.equal(dcc.previewCose(signed, [1]), dcc.canonicalXml(input));
    assert.equal(JSON.parse(key.verifyCose(signed, [1])).authenticated, true);
    assert.throws(() => key.openCose(signed, [2]));
} finally {
    key.free();
    signer.free();
}
