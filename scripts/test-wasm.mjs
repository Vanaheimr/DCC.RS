import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import init, * as dcc from '../target/browser/dcc.js';
const read = (name) => readFileSync(new URL('../' + name, import.meta.url));
await init({ module_or_path: read('target/browser/dcc_bg.wasm') });
const input = read('tests/fixtures/certificate.xml').toString('utf8');
assert.equal(dcc.schemaVersion(), '3.4.0-rc.4');
const unused = () => { throw Error('unexpected draw'); };
const half = { probability: '.5', samples: ['-1e-28', '0', '1e-28'] };
const scalar = JSON.parse(dcc.monteCarlo(JSON.stringify(half), unused));
assert.equal(scalar.mean, '0');
assert.throws(() => dcc.monteCarlo(JSON.stringify({ ...half, trials: 128 }), unused), /one simulation input/);
assert.throws(() => dcc.monteCarlo('{"trials":128,"capture":true}', unused), /capture/);
assert.equal(scalar.u, '0.' + '0'.repeat(27) + '1');
const random = new dcc.MonteCarloSampler(5n);
try {
    const result = JSON.parse(dcc.monteCarlo(
        JSON.stringify({ trials: 128, unit: '\\volt', capture: true }),
        () => random.rectangular('-1', '1'),
    ));
    const imported = JSON.parse(dcc.monteCarlo(
        JSON.stringify({ sampleXml: result.xml, unit: '\\volt' }), unused,
    ));
    assert.equal(imported.resultXml, result.resultXml);
    assert.throws(() => dcc.monteCarlo(JSON.stringify({ sampleXml: result.xml, unit: '\\one' }), unused));
    const joint = JSON.parse(dcc.monteCarloMany('{"trials":32}', () => {
        const x = random.normal('0', '1');
        return JSON.stringify([x, x]);
    }));
    assert.equal(joint.rank, 1);
    assert.equal(joint.correlation[0][1], '1');
    assert.throws(() => dcc.monteCarloMany('{"maxBatches":11,"maxTrials":109999}', unused), /Limit exceeded/);
    assert.throws(() => dcc.monteCarlo('{"trials":128}', unused), /model callback/);
} finally {
    random.free();
}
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

const gum = {
    estimate: '0', covariance: [['1', '.5'], ['.5', '1']], sensitivities: ['1', '-1'],
    k: '1', probability: '.95', unit: '\\volt', digits: 2, interval: 'symmetric', maxBatches: 2, capture: true,
};
let draws = 0;
const validation = JSON.parse(dcc.validateGum(JSON.stringify(gum), () => draws++ % 2 ? '1' : '-1'));
assert.equal(validation.status, 'validated');
assert.equal(draws, 20000);
const { xml, gumXml } = validation;
assert.deepEqual(JSON.parse(dcc.validateGum(JSON.stringify({ xml, gumXml, digits: 2 }), unused)),
    { comparison: validation.comparison });
assert.throws(() => dcc.validateGum(JSON.stringify({ ...gum, maxValues: 19999 }), unused), /Limit exceeded/);
assert.throws(() => dcc.validateGum(JSON.stringify(gum), () => 1), /decimal model output/);
const assess = (request) => JSON.parse(dcc.assessConformity(JSON.stringify(request)));
const tolerance = { upper: '0' };
assert.deepEqual(assess({ kind: 'global', tolerance, mean: '0', process: '1', measurement: '1' }),
    { pc: '0.5', pa: '0.5', consumer: '0.125', producer: '0.125' });
const item = { kind: 'standard', tolerance, measured: '0', u: '1', unit: '\\volt', capture: true };
const observed = assess(item);
assert.equal(observed.consumer, '0.5');
assert.equal(observed.producer, null);
assert.throws(() => assess({ kind: 'standard', tolerance, unit: '\\ampere', xml: observed.xml }), /unit/);
assert.throws(() => assess({ kind: 'pairs', tolerance, pairs: [['0', '0']], maxValues: 1 }), /Limit exceeded/);

// GUM G.6.4 and signed budgets, including the two matrix encodings.
assert.equal(dcc.studentFactor('.95', 'INF'), '1.9599639845400542');
assert.equal(dcc.studentFactor('.5', '1.999'), '1');
assert.throws(() => dcc.studentFactor('1', '3'), /probability/);
const propagate = request => JSON.parse(dcc.propagateGum(JSON.stringify(request)));
const calibrate = request => JSON.parse(dcc.calibrate(JSON.stringify(request)));
for (const format of ['compact', 'structured']) {
    const params = { format, jacobian: [['1', '-1']], budget: { degrees: ['10', '20'], probability: '.95' } };
    const prediction = propagate({ ...params, covariance: [['1', '0'], ['0', '4']] });
    assert.equal(prediction.budget.coverage.table, '27');
    assert.equal(prediction.budget.k, '2.0518305164802856');
    assert.deepEqual(propagate({ ...params, xml: prediction.xml }).budget, prediction.budget);
    const options = { percent: '.1', guarded: true };
    const curve = calibrate({ ...options, format, live: '200.20 V',
        reference: ['(100 ±0.02) V, k=2', '(300 ±0.06) V, k=2'], indicated: ['100.10 V', '300.30 V'] });
    const imported = calibrate({ ...options, transfer: curve.transfer });
    assert.equal(imported.mpe.compliant, false);
    assert.deepEqual(imported.received, curve.corrected);
    assert.deepEqual(imported.corrected, curve.corrected);
    assert.throws(() => calibrate({ transfer: curve.transfer, live: '2 V' }), /ambiguous/);
}
assert.throws(() => calibrate({ reference: ['1 V', '2 V'], indicated: ['1 V', '1000 mV'], live: '1 V' }), /points/);
assert.throws(() => propagate({ covariance: [['1']], jacobian: [['1']], budget: { degrees: [] } }), /degrees/);
