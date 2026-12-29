const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')

// Exercise the real translation files without launching Electron.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const names = ['getAllLanguages', 'getSystemLanguage', 'getLocalization']
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))

async function makeContext() {
    const context = {
        fs, path, __dirname: path.resolve(__dirname, '../src'), Translate: require('../src/Translate'),
        app: { getLocale: () => 'en-US' }, settings: { language: 'system' },
        localization: {}, monitorsThreadReady: false, sendToAllWindows() {}
    }
    vm.runInNewContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    await context.getAllLanguages()
    return context
}

test('system language selects the right Chinese script when the application locale is English', async () => {
    const ctx = await makeContext()
    for (const [id, tags] of [
        ['zh_Hans', ['zh', 'zh-CN', 'zh-SG', 'zh-Hans-CN', 'zh_Hans', 'zh-Hans-TW']],
        ['zh-Hant', ['zh-TW', 'zh-HK', 'zh-MO', 'zh-Hant-TW', 'zh-Hant-CN']]
    ]) {
        for (const tag of tags) {
            ctx.app.getPreferredSystemLanguages = () => [tag, 'en-US']
            ctx.getLocalization()
            assert.equal(ctx.localization.detected, id, tag)
            assert.ok(ctx.localization.desired.LANGUAGE, tag)
        }
    }
})

test('system language respects preference order, regional translations and fallbacks', async () => {
    const ctx = await makeContext()
    for (const [preferred, appLocale, expected] of [
        [['pt-BR'], 'en-US', 'pt-BR'],
        [['pt-PT', 'pt-BR'], 'en-US', 'pt'],
        [['en-GB'], 'en-US', 'en-GB'],
        [['invalid!', 'xx-YY', 'fr-CA'], 'en-US', 'fr'],
        [[], 'zh-HK', 'zh-Hant'],
        [['xx-YY'], 'xx', 'en']
    ]) {
        ctx.app.getPreferredSystemLanguages = () => preferred
        ctx.app.getLocale = () => appLocale
        ctx.getLocalization()
        assert.equal(ctx.localization.detected, expected)
        assert.ok(ctx.localization.desired.LANGUAGE)
    }
})

test('a manually selected file takes precedence over system preferences', async () => {
    const ctx = await makeContext()
    ctx.settings.language = 'zh_Hans'
    ctx.app.getPreferredSystemLanguages = () => ['zh-TW']
    ctx.getLocalization()
    assert.equal(ctx.localization.detected, 'zh_Hans')
    assert.ok(ctx.localization.desired.LANGUAGE)
})

test('the application locale can select each bundled translation without the preference API', async () => {
    const ctx = await makeContext()
    for (const { id } of ctx.localization.languages) {
        ctx.app.getLocale = () => id.replaceAll('_', '-')
        ctx.getLocalization()
        assert.equal(ctx.localization.detected, id)
        assert.ok(ctx.localization.desired.LANGUAGE, id)
    }
})
