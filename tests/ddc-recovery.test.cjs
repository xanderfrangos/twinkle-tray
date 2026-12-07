const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const {
    DDC_HANDLE_REFRESH_COOLDOWN_MS,
    isRecoverableDDCHandleError,
    createDDCHandleRecovery
} = require(path.join(root, 'src/ddc-recovery'))

function ddcError(win32Code, message = 'DDC/CI error') {
    const err = new Error(message)
    err.win32Code = win32Code
    return err
}

test('identifies stale physical monitor handle and dead I2C errors as recoverable', () => {
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC026258C)), true)
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC026258D)), true)
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC0262581)), true)
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC0262582)), true)
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC0262583)), true)
    // Signed 32-bit representation of 0xC026258C
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC026258C | 0)), true)
    assert.equal(isRecoverableDDCHandleError(new Error('Monitor not found')), true)
})

test('does not treat unsupported VCP or generic errors as stale handles', () => {
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC0262584)), false)
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC0262580)), false)
    assert.equal(isRecoverableDDCHandleError(ddcError(0xC0262587)), false)
    assert.equal(isRecoverableDDCHandleError(new TypeError('Invalid arguments')), false)
    assert.equal(isRecoverableDDCHandleError(null), false)
    assert.equal(isRecoverableDDCHandleError(undefined), false)
})

test('refreshes handles once and retries transparently when a handle goes stale', () => {
    let attempts = 0
    let refreshes = 0
    const recovery = createDDCHandleRecovery({
        refreshHandles: () => { refreshes++ }
    })

    const result = recovery.run(() => {
        attempts++
        if (attempts === 1) throw ddcError(0xC026258C, 'Failed to set VCP code value')
        return 'ok'
    }, 'setting VCP 0x10')

    assert.equal(result, 'ok')
    assert.equal(attempts, 2)
    assert.equal(refreshes, 1)
})

test('enforces cooldown between refresh attempts and recovers again after cooldown or reset', () => {
    let clock = 10000
    let refreshes = 0
    const recovery = createDDCHandleRecovery({
        cooldownMs: DDC_HANDLE_REFRESH_COOLDOWN_MS,
        now: () => clock,
        refreshHandles: () => { refreshes++ }
    })

    // First failure triggers one refresh and still fails (e.g. monitor powered off)
    assert.throws(() => recovery.run(() => { throw ddcError(0xC026258C) }), /DDC\/CI error/)
    assert.equal(refreshes, 1)

    // Subsequent failure within cooldown does not spam refreshHandles
    clock += DDC_HANDLE_REFRESH_COOLDOWN_MS - 1
    assert.throws(() => recovery.run(() => { throw ddcError(0xC026258C) }), /DDC\/CI error/)
    assert.equal(refreshes, 1)

    // Once cooldown expires, recovery refreshes again
    clock += 1
    let attempt = 0
    const value = recovery.run(() => {
        attempt++
        if (attempt === 1) throw ddcError(0xC026258D)
        return 75
    })
    assert.equal(value, 75)
    assert.equal(refreshes, 2)

    // resetCooldown allows immediate refresh
    recovery.resetCooldown()
    attempt = 0
    const afterReset = recovery.run(() => {
        attempt++
        if (attempt === 1) throw new Error('Monitor not found')
        return 50
    })
    assert.equal(afterReset, 50)
    assert.equal(refreshes, 3)
})

test('skips handle refresh when canRefresh is false (e.g. busy refreshing)', () => {
    let refreshes = 0
    const recovery = createDDCHandleRecovery({
        canRefresh: () => false,
        refreshHandles: () => { refreshes++ }
    })

    assert.throws(() => recovery.run(() => { throw ddcError(0xC026258C) }), /DDC\/CI error/)
    assert.equal(refreshes, 0)
})

test('does not refresh when the operation succeeds or throws a non-recoverable error', () => {
    let refreshes = 0
    const recovery = createDDCHandleRecovery({
        refreshHandles: () => { refreshes++ }
    })

    assert.equal(recovery.run(() => 42), 42)
    assert.throws(() => recovery.run(() => { throw ddcError(0xC0262584) }), /DDC\/CI error/)
    assert.equal(refreshes, 0)
})
