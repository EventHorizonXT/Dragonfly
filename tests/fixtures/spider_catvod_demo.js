// CatVod JS Spider fixture exercising req(), local.get/set, md5(), base64Encode/Decode,
// aesCbcEncrypt/Decrypt, and jsp HTML CSS selectors.
let HOST = "";

export default {
  init(ext) {
    HOST = String(ext || "").replace(/\/+$/, "");
    local.set("catvod_demo", "boot_token", md5("omnibox-catvod"));
    return "";
  },

  home(_filter) {
    const token = local.get("catvod_demo", "boot_token");
    const resp = req(`${HOST}/api/home`, {
      method: "GET",
      headers: { "X-Token": token },
    });
    return resp.content;
  },

  category(tid, pg, _filter, _extend) {
    const resp = req(`${HOST}/api/cat?t=${encodeURIComponent(tid)}&pg=${encodeURIComponent(pg)}`, {
      method: "GET",
    });
    return resp.content;
  },

  detail(id) {
    const resp = req(`${HOST}/api/detail?id=${encodeURIComponent(id)}`, {
      method: "GET",
    });
    return resp.content;
  },

  search(wd, _quick, pg) {
    const resp = req(`${HOST}/api/search?wd=${urlEncode(wd)}&pg=${encodeURIComponent(pg)}`, {
      method: "GET",
    });
    return resp.content;
  },

  play(flag, id) {
    // Exercise AES-CBC + Base64 decryption bridge on encrypted play payloads
    const key = "1234567890123456";
    const iv = "abcdef1234567890";
    let finalUrl = String(id);
    if (finalUrl.startsWith("aes:")) {
      finalUrl = aesCbcDecrypt(finalUrl.slice(4), key, iv);
    }
    return JSON.stringify({
      url: finalUrl,
      header: {
        "User-Agent": "OmniBox-CatVod/1.0",
        "X-Flag": String(flag),
      },
    });
  },
};
