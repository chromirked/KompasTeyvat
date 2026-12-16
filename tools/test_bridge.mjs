import assert from "node:assert/strict"
import {readFileSync} from "node:fs"
import vm from "node:vm"

const src = readFileSync(new URL("../rust/crates/kt-app/src/webview_bridge.rs", import.meta.url), "utf8")
const script = src.match(/const HOYOLAB_SYNC_JS: &str = r#"([\s\S]*?)"#;/)[1]

for (const transport of ["fetch", "xhr"]) {
  for (const map of [2, 7, 9, 34, 36]) {
    for (const size of [0, 1, 16, 303]) {
      const url = "https://sg-public-api.hoyolab.com/mark_list"
      const ids = Array.from({length: size}, (_, i) => String(i + 1))
      const data = {retcode: 0, data: {marked_point_ids: [...ids, ...ids]}}
      const messages = []
      let timer
      class Request {
        open() {}
        addEventListener(_, listener) { this.onLoad = listener }
        send() {
          this.responseText = JSON.stringify(data)
          this.status = 200
          this.onLoad()
        }
      }
      const ctx = vm.createContext({
        XMLHttpRequest: Request,
        location: {hash: "#/map/" + map, search: ""},
        setTimeout: fn => { timer = fn; return 1 },
        clearTimeout() {}, setInterval() {},
        window: {
          addEventListener() {},
          close() { assert.fail("page closed the native window") },
          ipc: {postMessage: s => messages.push(JSON.parse(s))},
          fetch: async () => ({clone: () => ({json: async () => data})})
        }
      })
      vm.runInContext(script, ctx)
      vm.runInContext(script, ctx)
      ctx.window.close()
      if (transport === "fetch") {
        await ctx.window.fetch(url)
        await new Promise(resolve => setImmediate(resolve))
      } else {
        const req = new Request()
        req.open("GET", url)
        req.send()
      }
      timer()
      assert.equal(messages.length, 1)
      assert.equal(messages[0].logged_in, true)
      assert.equal(messages[0].map_id, map)
      assert.deepEqual(messages[0].marked_ids, ids)
    }
  }
}
console.log("40 offline WebView2 bridge cases passed")
