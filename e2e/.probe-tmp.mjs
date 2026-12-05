import fs from 'node:fs';
import { launch, quit, jxa, sleep } from './lib/macos.mjs';
const OUT = '/private/tmp/claude-501/s/259595585136/scratchpad/ax-probe.txt';
const running = await launch({ openSetupOnLaunch: true });
const dump = (label) => jxa(`
    ObjC.import('ApplicationServices');
    const get = (el, n) => { const r = Ref(); return $.AXUIElementCopyAttributeValue(el, $(n), r) === 0 ? ObjC.castRefToObject(r[0]) : null; };
    const str = (el, n) => { const v = get(el, n); try { return v && v.isKindOfClass($.NSString) ? v.js : null; } catch { return null; } };
    const kids = (el) => { const v = get(el, 'AXChildren'); const o = []; for (let i = 0; v && i < v.count; i++) o.push(v.objectAtIndex(i)); return o; };
    const app = $.AXUIElementCreateApplication(args.pid);
    if (args.enable) {
      $.AXUIElementSetAttributeValue(app, $('AXEnhancedUserInterface'), $.kCFBooleanTrue);
      $.AXUIElementSetAttributeValue(app, $('AXManualAccessibility'), $.kCFBooleanTrue);
    }
    const out = ['== ' + args.label];
    const walk = (el, d) => { if (d > 40 || out.length > 300) return; const role = str(el,'AXRole'); const t = [str(el,'AXTitle'), str(el,'AXDescription'), str(el,'AXValue')].filter(Boolean).join(' | '); out.push('  '.repeat(Math.min(d,12)) + role + ' ' + (t || '').slice(0,70)); for (const k of kids(el)) walk(k, d+1); };
    const wins = get(app, 'AXWindows'); for (let i = 0; wins && i < wins.count; i++) walk(wins.objectAtIndex(i), 0);
    return out;`, { pid: running.pid, label, enable: label !== 'plain' });
try {
  await sleep(10000);
  const a = await dump('plain');
  const b = await dump('enhanced');
  await sleep(3000);
  const c = await dump('enhanced-after-3s');
  fs.writeFileSync(OUT, [...a, ...b, ...c].join('\n'));
  console.log('wrote ax-probe.txt', a.length, b.length, c.length);
} finally { await quit(running); }
