// Exact ordinary-file reupload content + FILE single-forward builder, synthetic only.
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
for (const name of ['MSG_FILE', 'MSG_PHOTO', 'MSG_PHOTO_2', 'MSG_DOODLE', 'MSG_VIDEO', 'MSG_VOICE', 'MSGTYPE_FORWARD_PHOTO', 'MSGTYPE_FORWARD_FILE']) {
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
const contentOffset = source.lastIndexOf('static safeParseJson(e) {', source.indexOf('static createContentForward('));
const FileNames = vm.runInNewContext('(class {' + section('static safeParseJson(e) {', 'static safeStringify(e) {', contentOffset) + section('static formatFileNameBeforeSend(e) {', 'static isFolder(e) {') + section('static getExtension(e) {', 'static getClone(e) {') + '})');
const contentMethods = section('static createContentForward(', 'static async getLocalPathFromMessage(');
const Content = vm.runInNewContext('(class {' + contentMethods + '})', {
    a: {a: Object.assign}, i: wireConstants,
    r: {default: {toHttps: value => { assert(value.startsWith("https://")); return value; }, getExtension: FileNames.getExtension}},
    _: {
        safeParseJson: FileNames.safeParseJson,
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
    i: {default: {encodeAES: text => text, getFwAdditionalParams: RefHelper.getFwAdditionalParams, formatFileNameBeforeSend: FileNames.formatFileNameBeforeSend,
        getGroupIdFromConversationId: id => id.slice(groupPrefix.length)}},
    _: {a: {FILE: 'file'}}, s: {default: {}}, zconsole: {zsymb: () => {}},
});
Api._getCommonParams = () => 'zpw_ver=681&zpw_type=24';
Api.transformParams = (_name, clientId) => assert.equal(clientId, '7001');
Api._postSendMsg = (endpoint, form, _retry, metric, _sub, clientId) => ({
    endpoint, payload: JSON.parse(decodeURIComponent(form.slice('params='.length))), metric, clientId,
});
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
    assert.equal(wireConstants.MSG_FILE, 19);
    assert.equal(wireConstants.MSGTYPE_FORWARD_FILE, 1);
    const bytes = Buffer.from('Synthetic ordinary file, exact bytes.\nDữ liệu thử.\n', 'utf8');
    const checksum = crypto.createHash('md5').update(bytes).digest('hex');
    const cases = [];
    for (const [name, title, params, stringParams, topFileId] of [
        ['native_file', 'Tài liệu.txt', {fileSize: bytes.length, checksum, checksumSha: '', fileExt: 'txt', fdata: '{}', fType: 1}, false],
        ['string_size_and_nfc_name', 'Tài liệu.TXT', {fileSize: String(bytes.length), checksum, fileExt: ''}, true],
        ['absent_optional_params', 'Bản ghi.txt', {fileSize: bytes.length, checksum}, true],
        ['object_params_string_source_id', 'Tệp.txt', {fileSize: bytes.length, checksum, fileId: 'source_file_48001'}, false],
        ['object_params_numeric_source_id', 'Tệp.txt', {fileSize: bytes.length, checksum, fileId: 48001}, false],
        ['string_params_string_source_id', 'Tệp.txt', {fileSize: bytes.length, checksum, fileId: 'source_file_48001'}, true],
        ['string_params_numeric_source_id', 'Tệp.txt', {fileSize: bytes.length, checksum, fileId: 48001}, true],
        ['top_string_id_ignored', 'Tệp.txt', {fileSize: bytes.length, checksum}, false, 'source_top_48002'],
        ['top_numeric_and_distinct_params_id', 'Tệp.txt', {fileSize: bytes.length, checksum, fileId: 'source_file_48001'}, true, 48002],
    ]) {
        const original = {msgId: '9001', cliMsgId: '8001', sendDttm: 1700000000123,
            fromUid: '22', toUid: '22', msgType: wireConstants.MSG_FILE,
            message: {title, href: 'https://synthetic.zdn.vn/source-file', description: '', params: stringParams ? JSON.stringify(params) : params}};
        if (topFileId !== undefined) original.message.fileId = topFileId;
        const upload = {urlRes: {fileAsync: {fileUrl: 'https://synthetic.zdn.vn/reuploaded-file', fileId: 'fresh_upload_59001'}}, uploadData: {checksum}};
        const prepared = Content.createContentForward(false, [upload], original);
        assert.equal(prepared.content.url, upload.urlRes.fileAsync.fileUrl);
        assert.equal(prepared.content.checksum, checksum);
        assert.equal(prepared.content.size, params.fileSize);
        assert.equal(prepared.content.fType, params.fType || 1);
        assert.equal(prepared.content.thumb, undefined);
        assert.equal(prepared.content.fileId, undefined);
        assert.equal(prepared.params.fileId, params.fileId);
        assert.equal(JSON.parse(prepared.content.params).fileId, params.fileId);
        assert.notEqual(prepared.params.fileId, upload.urlRes.fileAsync.fileId);
        const forwardRefLog = refs.p(original, {send2Me: false});
        const additional = {forwardRefLog, decorLog: refs.E(forwardRefLog)};
        const wire = Api.forwardMessage('33', wireConstants.MSGTYPE_FORWARD_FILE, prepared.content, '7001', null, null, additional);
        assert.equal(wire.endpoint.path, '/api/message/forward');
        assert.equal(wire.endpoint.domainType, 'file');
        assert.equal(wire.payload.msgType, 1);
        assert.equal(wire.payload.toId, '33');
        assert.equal(wire.payload.clientId, '7001');
        assert.equal(wire.payload.ttl, 0);
        assert.equal(JSON.parse(wire.payload.msgInfo).fileName, title.normalize());
        assert.equal(JSON.parse(wire.payload.msgInfo).reference, RefHelper.getFwAdditionalParams(additional));
        // The native canonical media mirrors updateMessageObjectContent: fresh
        // href, source title normalized for send, and the updated original params.
        const canonical = {title: title.normalize(), description: '', href: prepared.content.url, params: prepared.params};
        const groupWire = Api.forwardMessage(groupPrefix + '44', wireConstants.MSGTYPE_FORWARD_FILE,
            prepared.content, '7001', null, null, additional);
        assert.equal(groupWire.endpoint.path, '/api/group/forward');
        assert.equal(groupWire.endpoint.domainType, 'file');
        assert.equal(groupWire.metric, 11818);
        assert.equal(groupWire.payload.grid, '44');
        assert.equal(groupWire.payload.visibility, 0);
        assert.equal(groupWire.payload.toId, undefined);
        assert.equal(groupWire.payload.imei, undefined);
        assert.equal(groupWire.payload.msgType, 1);
        assert.equal(groupWire.payload.clientId, '7001');
        assert.equal(groupWire.payload.ttl, 0);
        assert.equal(groupWire.payload.msgInfo, wire.payload.msgInfo);
        assert.equal(groupWire.payload.decorLog, wire.payload.decorLog);
        cases.push({name, original, upload, prepared, wire, groupWire, canonical});
    }
    const receipt = {msgId: '9901', ts: 1700000001000, clientId: '7001', toId: '33'};
    Controller.response = {status: 200, data: {error_code: 0, data: JSON.stringify({error_code: 0, data: receipt})}};
    const decoded = await new Controller().apiForwardMessage('33', wireConstants.MSGTYPE_FORWARD_FILE,
        cases[0].prepared.content, '7001', null, null, null);
    assert.deepEqual(JSON.parse(JSON.stringify(decoded)), receipt);
    const ordinaryResponses = [];
    for (const [name, data] of [
        ['ordinary_group_msg_id', {msgId: '9901', ts: 1700000001000, clientId: '7001', grid: '44'}],
        ['ordinary_group_no_recipient_echo', {msgId: '9901', ts: 1700000001000}],
        ['e2ee_id_not_normalized_by_ordinary_reader', {minGlobalMsgId: '9901', ts: 1700000001000}],
    ]) {
        Controller.response = {status: 200, data: {error_code: 0,
            data: JSON.stringify({error_code: 0, data})}};
        const groupDecoded = await new Controller().apiForwardMessage(groupPrefix + '44',
            wireConstants.MSGTYPE_FORWARD_FILE, cases[0].prepared.content, '7001', null, null, null);
        assert.deepEqual(JSON.parse(JSON.stringify(groupDecoded)), data);
        ordinaryResponses.push({name, data: groupDecoded});
    }
    const output = JSON.stringify({
        provenance: 'Exact source createContentForward ordinary FILE reupload, getExtension, NFC formatFileNameBeforeSend, direct/group single FILE forward and apiForwardMessage/kCOK reader. Invented IDs, HTTPS URLs, bytes, identity AES and receipt. Does not establish production ACK shape or resource lifecycle; no clone or normal asyncfile/msg final dispatch.',
        bytesBase64: bytes.toString('base64'), checksum, cases, receipt: decoded, ordinaryResponses,
    }, null, 2) + '\n';
    const destination = path.join(__dirname, 'file_forward.json');
    if (process.argv.includes('--write')) fs.writeFileSync(destination, output);
    else assert.equal(fs.readFileSync(destination, 'utf8'), output);
    console.log('Original ordinary FILE reupload forward oracle: ' + cases.length + ' direct + group cases, 3 group response-reader cases');
}
main().catch(error => { console.error(error); process.exitCode = 1; });
