// Exact ordinary-photo reupload content + single-forward builders, synthetic only.
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.resolve(__dirname,
    '../../../../pc-dist/lazy/default-login-main-startup-shared-worker-znotification.9e3e92e88644da772301.js'), 'utf8');
function section(start, end, offset = 0) {
    const from = source.indexOf(start, offset);
    const to = source.indexOf(end, from);
    assert(from >= 0 && to > from, 'Missing original source anchor: ' + start);
    return source.slice(from, to);
}
const constants = {};
const define = (target, key, getter) => Object.defineProperty(target, key, {get: getter});
vm.runInNewContext('({' + section('Ubns: function(', 'UcEE: function(').trim().replace(/,$/, '') + '})')
    .Ubns({}, constants, {d: define});
const messageModule = source.slice(source.indexOf('"1pet": function('), source.indexOf('"1pet": function(') + 120000);
const wireConstants = {};
for (const name of ['MSG_FILE', 'MSG_PHOTO', 'MSG_PHOTO_2', 'MSG_DOODLE', 'MSG_VIDEO', 'MSG_VOICE', 'MSGTYPE_FORWARD_PHOTO']) {
    const at = messageModule.indexOf('"' + name + '",');
    assert(at >= 0);
    const symbol = messageModule.slice(at, at + 120).match(/return (\w+)/)[1];
    wireConstants[name] = Number(messageModule.match(new RegExp('\\b' + symbol + ' = (\\d+),'))[1]);
}
const groupPrefix = source.match(/\bje = "([^"]+)",/)[1];
const refModule = source.indexOf('e2PW: function(');
const refs = vm.runInNewContext('(() => { const ' +
    section('h = e => o.default.md5(e)', '            function f(t)', refModule) +
    'return {p, E}; })()', {
    s: {a: Object.assign}, i: constants, o: {default: {
        md5: value => crypto.createHash('md5').update(value).digest('hex'),
    }},
    r: {a: id => id.replace(/^g/, ''), b: () => false},
    l: {ModuleContainer: {resolve: () => ({getSession: () => ({userId: '11'})})}},
    c: {a: {}}, d: {GROUPID_PREFIX: groupPrefix}, A: {q: {isCommunity: () => false}},
    u: {default: {sendToMeId: '999'}},
});
const contentMethods = section('static createContentForward(', 'static async getLocalPathFromMessage(');
const Content = vm.runInNewContext('(class {' + contentMethods + '})', {
    a: {a: Object.assign}, i: wireConstants,
    _: {
        safeParseJson: text => JSON.parse(text),
        safeStringify: value => JSON.stringify(value),
        safeConvertUrlHttpToHttps: text => text.replace(/^http:/, 'https:'),
        getPhotoUrlFromResponseUpload: vm.runInNewContext('(' + section('_.getPhotoUrlFromResponseUpload = e => {', '            t.a = _').trim().replace(/^_\.getPhotoUrlFromResponseUpload = /, '').replace(/;$/, '') + ')'),
    },
});
const ttlModule = source.indexOf('iiq4: function(');
const ttl = vm.runInNewContext('(() => { const ' + section('c = (e = []) => e.map',
    '                A = (e, t = {}) => {', ttlModule).trim().replace(/,$/, ';') +
    'return {f:d}; })()', {a: {a: Object.assign}, i: {a: () => 0}});
const RefHelper = vm.runInNewContext('(class {' + section('static getFwAdditionalParams(e) {',
    'static getPhoneNumberPro(e) {') + '})', {G: constants});
const Api = vm.runInNewContext('(class {' + section('static transformForwardMessage(',
    'static getImportantMsg(') + '})', {
    a: {a: Object.assign}, y: {...ttl, b: value => value},
    r: {...wireConstants, GROUPID_PREFIX: groupPrefix},
    D: {a: {getZaloClientID: () => 'synthetic-device'}},
    N: {a: {getVisibility: () => 0}},
    i: {default: {encodeAES: text => text, getFwAdditionalParams: RefHelper.getFwAdditionalParams,
        getGroupIdFromConversationId: id => id.slice(groupPrefix.length)}},
    _: {a: {FILE: 'file'}}, s: {default: {}}, zconsole: {zsymb: () => {}},
});
Api._getCommonParams = () => 'zpw_ver=681&zpw_type=24';
Api.transformParams = (_name, clientId) => assert.equal(clientId, '7001');
Api._postSendMsg = (endpoint, form, _retry, metric, _sub, clientId) => ({
    endpoint, payload: JSON.parse(decodeURIComponent(form.slice('params='.length))), metric, clientId,
});
const original = {
    msgId: '9001', cliMsgId: '8001', sendDttm: 1700000000123,
    fromUid: '22', toUid: '22', msgType: wireConstants.MSG_PHOTO,
    message: {title: 'Chú thích tiếng Việt', params: JSON.stringify({width: 1200, height: 800})},
};
const upload = {urlRes: {fileAsync: {
    rawUrl: 'https://synthetic.zdn.vn/new-original.jpg',
    normalUrl: 'https://synthetic.zdn.vn/new-normal.jpg',
    hdUrl: 'https://synthetic.zdn.vn/new-hd.jpg',
    thumbUrl: 'https://synthetic.zdn.vn/new-thumb.jpg',
}}};
const result = Content.createContentForward(false, [upload], original, {
    isJXL: false, mainUploadMetadata: {width: 600, height: 400},
});
assert.equal(result.content.width, 600);
assert.equal(result.content.height, 400);
assert.equal(result.content.oriUrl, upload.urlRes.fileAsync.rawUrl);
assert.equal(result.content.hdUrl, upload.urlRes.fileAsync.rawUrl);
assert.equal(result.content.properties, undefined);
assert.equal(result.content.jcp, JSON.stringify({convertible: 'jxl'}));
const forwardRefLog = refs.p(original, {send2Me: false});
const additional = {forwardRefLog, decorLog: refs.E(forwardRefLog)};
const wire = Api.forwardMessage('33', wireConstants.MSGTYPE_FORWARD_PHOTO, result.content, '7001', null, null, additional);
assert.equal(wireConstants.MSGTYPE_FORWARD_PHOTO, 2);
assert.equal(wire.endpoint.path, '/api/message/forward');
assert.equal(wire.endpoint.domainType, 'file');
assert.equal(wire.payload.clientId, '7001');
assert.equal(wire.payload.msgType, 2);
assert.equal(wire.payload.toId, '33');
assert.equal(wire.payload.ttl, 0);
const info = JSON.parse(wire.payload.msgInfo);
assert.equal(info.reference, RefHelper.getFwAdditionalParams(additional));
const groupWire = Api.forwardMessage(groupPrefix + '44', wireConstants.MSGTYPE_FORWARD_PHOTO,
    result.content, '7001', null, null, additional);
assert.equal(groupWire.endpoint.path, '/api/group/forward');
assert.equal(groupWire.endpoint.domainType, 'file');
assert.equal(groupWire.payload.grid, '44');
assert.equal(groupWire.payload.visibility, 0);
assert.equal(groupWire.payload.toId, undefined);
assert.equal(groupWire.payload.imei, undefined);
assert.equal(groupWire.metric, 11818);
assert.equal(groupWire.payload.msgInfo, wire.payload.msgInfo);
assert.equal(groupWire.payload.decorLog, wire.payload.decorLog);

// The original ordinary wrapper passes the decrypted inner data through unchanged.
// Synthetic inputs establish this reader contract, never a real server ACK shape.
const responseModule = section('kCOK: function(', 'kCjk: function(');
const unwrap = vm.runInNewContext('(' + responseModule.slice(responseModule.indexOf('const r = ') + 10,
    responseModule.lastIndexOf('}))') + 3).trim() + ')', {
    s: {default: {decodeAES: value => value, logCoreError: () => {}}},
    a: {ERR_KICK_OUT: -999}, i: {a: {}}, o: {},
});
const Controller = vm.runInNewContext('(class {' + section('apiForwardMessage(e, t, n, a, s, o, l) {',
    'forwardMessage(t, n, a, o = 0') + '})', {
    Ye: {a: {instance: () => ({isOnE2ee: () => false})}},
    r: {default: {forwardMessage: () => Promise.resolve(Controller.response)}},
    ie: {a: unwrap}, R: {default: {retryConfig: {enable_add_missing_retry: false}}},
});
async function main() {
    const ordinaryResponses = [];
    for (const [name, data] of [
        ['ordinary_group_msg_id', {msgId: '9901', ts: 1700000001000, clientId: '7001', grid: '44'}],
        ['ordinary_group_no_recipient_echo', {msgId: '9901', ts: 1700000001000}],
        ['e2ee_id_not_normalized_by_ordinary_reader', {minGlobalMsgId: '9901', ts: 1700000001000}],
    ]) {
        Controller.response = {status: 200, data: {error_code: 0,
            data: JSON.stringify({error_code: 0, data})}};
        const decoded = await new Controller().apiForwardMessage(groupPrefix + '44',
            wireConstants.MSGTYPE_FORWARD_PHOTO, result.content, '7001', null, null, additional);
        assert.deepEqual(JSON.parse(JSON.stringify(decoded)), data);
        ordinaryResponses.push({name, data: decoded});
    }
    const output = JSON.stringify({
        provenance: 'Exact source createContentForward ordinary photo reupload, direct/group single FILE forward request/reference builders and apiForwardMessage/kCOK ordinary response unwrap, synthetic IDs/URLs/receipts and identity AES. Receipts prove unchanged inner-data reader behavior, not production ACK shape or CDN lifecycle; native separately requires ordinary msgId, positive ts and matching optional recipient/client echoes.',
        original, upload, prepared: result, wire, groupWire, ordinaryResponses,
    }, null, 2) + '\n';
    const destination = path.join(__dirname, 'photo_forward.json');
    if (process.argv.includes('--write')) fs.writeFileSync(destination, output);
    else assert.equal(fs.readFileSync(destination, 'utf8'), output);
    console.log('Original ordinary photo reupload forward oracle: direct + group, 3 response-reader cases');
}
main().catch(error => { console.error(error); process.exitCode = 1; });
