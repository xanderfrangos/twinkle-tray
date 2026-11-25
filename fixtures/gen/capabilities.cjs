// parseCapabilitiesString from node-ddcci, over real and malformed reports.
const { load, write } = require('./load.cjs')

const file = 'src/modules/node-ddcci/index.js'
const { parseCapabilitiesString } = load(file, ['parseCapabilitiesString'])

const reports = [
    // Real-world reports (Dell, LG, Samsung, BenQ, HP, Acer styles)
    '(prot(monitor)type(LCD)model(U2415)cmds(01 02 03 07 0C E3 F3)vcp(02 04 05 08 10 12 14(05 08 0B 0C) 16 18 1A 52 60(01 0F 11) AA(01 02) AC AE B2 B6 C6 C8 C9 D6(01 04 05) DC(00 02 03 05) DF E0 E1 E2(00 01 02 04 0E 12 14 19) F0(00 08) F1(01 02) F2 FD)mswhql(1)asset_eep(40)mccs_ver(2.1))',
    '(prot(monitor)type(LCD)model(LG FULLHD)cmds(01 02 03 0C E3 F3)vcp(02 04 05 08 0B 0C 10 12 14(05 06 08 0B) 16 18 1A 52 60(01 03 04) 6C 6E 70 87 AC AE B2 B6 C0 C6 C8 C9 D6(01 04) DF 62 8D F4 F5(00 01 02) F6(00 01 02) 4D 4E 4F 15(01 06 11 13 14 28 29 32 48) F7(00 01 02 03) F8(00 01) F9 E4 E5 E6 E7 E8 E9 EA EB EF FD(00 01) FE(00 01 02) FF)mccs_ver(2.1)mswhql(1))',
    '(prot(monitor)type(lcd)SAMSUNGcmds(01 02 03 07 0C E3 F3)vcp(02 04 05 08 10 12 14(05 08 0B 0C) 16 18 1A 52 60(01 03 04 05 06 07 08 0F 10 11 12) 62 87 AC AE B2 B6 C6 C8 C9 D6(01 04 05) DC(00 01 02 03 05 08) DF E0(00 01 02 03 04 05 06 07) )mswhql(1)mccs_ver(2.2))',
    '(prot(monitor)type(LCD)model(BenQ GW2780)cmds(01 02 03 07 0C F3)vcp(02 04 05 08 0B 0C 10 12 14(04 05 08 0B) 16 18 1A 52 60(01 03 0F 11) 62 86(02 05) 87 8D(01 02) AC AE B6 C0 C6 C8 C9 CA(01 02) CC(01 02 03 04 05 06 07 08 09 0A 0C 0D 14 16 1E) D6(01 05) DC(00 0B 0C 0D 0E 0F 10 11 12 13) DF FF)mccs_ver(2.2)mswhql(1))',
    '(prot(monitor)type(LCD)model(HP E24 G4)cmds(01 02 03 07 0C E3 F3)vcp(02 04 05 08 10 12 14(01 02 04 05 08 0B) 16 18 1A 52 60( 0F 11 12) 62 6C 6E 70 86(02 03 05 07) 87 AC AE B6 C0 C6 C8 C9 CA(01 02) CC(02 03 04 05 07 08 09 0A 0D) D6(01 04 05) DC(01 03 04 08) DF E9(00 02) EA FF)mswhql(1)asset_eep(40)mccs_ver(2.2))',
    // Codes and values packed without spaces
    '(prot(monitor)type(LCD)model(ACER)cmds(01020307 0C)vcp(0210121416181A60(010304)6C6E70D6(0105))mccs_ver(2.0))',
    // Case and spacing of the list name
    'vcp(10 12)',
    'VCP(10 12 62)',
    'Vcp (10 12)',
    '(prot(monitor)VCP \t(10 12 D6(01 04)))',
    // Nested sub-lists inside value lists
    'vcp(02 14(01 05 (06 07) 08) 60(0F (11 (12)) 10) 62)',
    'vcp(8D(01 02(03)) DC)',
    // NUL characters (some drivers pad the string)
    'vcp(10\u000012 14(05\u000008))\u0000\u0000',
    // Lower-case hex
    'vcp(10 12 d6(01 04 05) e0(0a 0b))',
    // Truncated: missing closing parentheses
    '(prot(monitor)vcp(10 12 14(05 08',
    '(prot(monitor)vcp(10 12 60(0F 11',
    'vcp(10 12',
    // Odd-length codes and values
    'vcp(10 1 12)',
    'vcp(10 12 1)',
    'vcp(60(1) 62)',
    'vcp(60(0F 1) 62)',
    'vcp(60(0F 1)) x',
    // Bad hex digits
    'vcp(60(GG 1G G1 0F))',
    'vcp(ZZ 10)',
    // Tabs and newlines are not removed
    'vcp(10\t12\n14)',
    // Duplicate codes keep first position, last values
    'vcp(60(01) 10 60(0F 11))',
    // Empty and odd shapes
    '',
    'vcp()',
    'vcp( )',
    'vcp(',
    'vcp',
    'no list here',
    'cmds(01 02)',
    '()',
    'vcp(()) ',
    'vcp(((10)))',
    'vcp(10))extra(vcp(12))',
    'vcp( 10 12 )',
    'vcp(10 12) ',
    'vcp(é1 12)',
]

const cases = reports.map(report => {
    const result = parseCapabilitiesString(report)
    return {
        report,
        // Ordered pairs, so the order the JavaScript object had is explicit
        result: result === false ? false : Object.entries(result),
    }
})

write('capabilities', file + ' parseCapabilitiesString', cases)
