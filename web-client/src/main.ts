import { bootstrapApplication } from '@angular/platform-browser';
import { appConfig } from './app/app.config';
import { App } from './app/app';
import { loadPrefs } from './app/core/prefs';
import { applyTheme } from './app/core/theme';

applyTheme(loadPrefs().theme);
bootstrapApplication(App, appConfig).catch((err) => console.error(err));
