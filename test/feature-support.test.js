const test = require("node:test")
const assert = require("node:assert")
const { getVcpSupport } = require("../src/feature-utils")

test("getVcpSupport reports a listed array feature as supported", () => {
    assert.equal(getVcpSupport({ "0x12": [74, 100] }, "0x12"), "supported")
})

test("getVcpSupport reports a false feature as unsupported", () => {
    assert.equal(getVcpSupport({ "0x12": false }, "0x12"), "unsupported")
})

test("getVcpSupport treats a populated feature list without the code as unsupported", () => {
    assert.equal(getVcpSupport({ "0x10": [80, 100, 0] }, "0x12"), "unsupported")
})

test("getVcpSupport treats a missing or empty list as unknown", () => {
    // This is the state during a fast monitor refresh, before the feature scan
    assert.equal(getVcpSupport({}, "0x12"), "unknown")
    assert.equal(getVcpSupport(undefined, "0x12"), "unknown")
    assert.equal(getVcpSupport(null, "0x12"), "unknown")
})

test("getVcpSupport does not treat inherited properties as features", () => {
    assert.equal(getVcpSupport(Object.create({ "0x12": [50, 100] }), "0x12"), "unknown")
})
