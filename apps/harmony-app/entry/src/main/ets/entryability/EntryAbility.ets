import UIAbility from '@ohos.app.ability.UIAbility';
import window from '@ohos.window';
import { BusinessError } from '@ohos.base';
import hilog from '@ohos.hilog';
import { OmniBoxBridge, humanizeHarmonyError } from '../bridge/OmniBoxBridge';

const LOG_DOMAIN = 0x0001;
const LOG_TAG = 'OmniBoxAbility';

export default class EntryAbility extends UIAbility {
  onForeground(): void {
    AppStorage.setOrCreate<boolean>('appForeground', true);
  }

  onBackground(): void {
    AppStorage.setOrCreate<boolean>('appForeground', false);
  }

  async onWindowStageCreate(windowStage: window.WindowStage): Promise<void> {
    try {
      PersistentStorage.persistProp<boolean>('backgroundPlayback', false);
    } catch {
      AppStorage.setOrCreate<boolean>('backgroundPlayback', false);
    }
    AppStorage.setOrCreate<string>('coreDataDir', this.context.filesDir);
    try {
      const info = await OmniBoxBridge.initApp(this.context.filesDir);
      AppStorage.setOrCreate<string>('coreInitError', '');
      hilog.info(LOG_DOMAIN, LOG_TAG, 'Rust core ready: backend=%{public}s sites=%{public}d',
        info.player_backend, info.site_count);
    } catch (err) {
      const friendly = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '本地核心启动失败，请重试');
      AppStorage.setOrCreate<string>('coreInitError', friendly);
      hilog.error(LOG_DOMAIN, LOG_TAG, 'Core init failed: %{public}s', String(err));
    }

    windowStage.loadContent('pages/Index', (err: BusinessError): void => {
      if (err && err.code) {
        hilog.error(LOG_DOMAIN, LOG_TAG, 'Failed to load Index page: %{public}s', JSON.stringify(err));
      }
    });
  }
}
