// Signatures of the async exports registered by entry/src/main/cpp/napi_init.cpp.
declare module 'libomnibox_napi.so' {
  interface OmniBoxNative {
    initApp(dataDir: string): Promise<string>;
    getState(): Promise<string>;
    setHomeSite(repoId: string, siteKey: string): Promise<string>;
    syncRepo(url: string): Promise<string>;
    getHome(siteKey: string): Promise<string>;
    searchStream(keyword: string, page: number, onEvent: (json: string) => void): Promise<string>;
    getDetail(siteKey: string, vodId: string): Promise<string>;
    resolvePlay(siteKey: string, flag: string, url: string): Promise<string>;
    saveHistory(history: string): Promise<string>;
    listHistory(limit: number, offset: number): Promise<string>;
    syncWebDav(config: string, deviceId: string): Promise<string>;
    updateGetPrefs(): Promise<string>;
    updateSetPrefs(preferences: string): Promise<string>;
    updateCheck(version: string, build: number, platform: string, route: string): Promise<string>;
    updateStartDownload(asset: string, destination: string, route: string): Promise<string>;
    updatePollDownload(taskId: number): Promise<string>;
    updateCancelDownload(taskId: number): Promise<string>;
  }
  const native: OmniBoxNative;
  export default native;
}
