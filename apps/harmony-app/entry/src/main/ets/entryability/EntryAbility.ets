import UIAbility from '@ohos.app.ability.UIAbility';
import window from '@ohos.window';
import hilog from '@ohos.hilog';
import { OmniBoxBridge } from '../bridge/OmniBoxBridge';

const LOG_DOMAIN = 0x0001;
const LOG_TAG = 'OmniBoxAbility';

export default class EntryAbility extends UIAbility {
  async onWindowStageCreate(windowStage: window.WindowStage): Promise<void> {
    try {
      const info = await OmniBoxBridge.initApp(this.context.filesDir);
      hilog.info(LOG_DOMAIN, LOG_TAG, 'Rust core ready: backend=%{public}s sites=%{public}d',
        info.player_backend, info.site_count);
    } catch (err) {
      hilog.error(LOG_DOMAIN, LOG_TAG, 'Core init failed: %{public}s', String(err));
    }

    windowStage.loadContent('pages/Index', (err) => {
      if (err && err.code) {
        hilog.error(LOG_DOMAIN, LOG_TAG, 'Failed to load Index page: %{public}s', JSON.stringify(err));
      }
    });
  }
}
