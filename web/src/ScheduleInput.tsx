import { useState } from 'react';
import { Field } from './ui.tsx';

const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
type Pattern =
  | { kind: 'minutes'; every: number }
  | { kind: 'hourly'; minute: number }
  | { kind: 'daily' | 'weekdays' | 'weekly'; time: string; day: number }
  | { kind: 'custom' };

function read(cron: string): Pattern {
  const every = /^\*\/(\d+) \* \* \* \*$/.exec(cron);
  if (every) return { kind: 'minutes', every: Number(every[1]) };
  const hourly = /^(\d+) \* \* \* \*$/.exec(cron);
  if (hourly) return { kind: 'hourly', minute: Number(hourly[1]) };
  const daily = /^(\d+) (\d+) \* \* (\*|1-5|[0-6])$/.exec(cron);
  if (!daily) return { kind: 'custom' };
  const [, minute, hour, days] = daily as unknown as [string, string, string, string];
  const time = `${hour.padStart(2, '0')}:${minute.padStart(2, '0')}`;
  return days === '*' ? { kind: 'daily', time, day: 1 } : days === '1-5' ? { kind: 'weekdays', time, day: 1 } : { kind: 'weekly', time, day: Number(days) };
}

function write(p: Exclude<Pattern, { kind: 'custom' }>) {
  if (p.kind === 'minutes') return `*/${p.every} * * * *`;
  if (p.kind === 'hourly') return `${p.minute} * * * *`;
  const [hour, minute] = p.time.split(':').map(Number);
  return `${minute} ${hour} * * ${p.kind === 'daily' ? '*' : p.kind === 'weekdays' ? '1-5' : p.day}`;
}

const START: Record<Pattern['kind'], Pattern> = {
  minutes: { kind: 'minutes', every: 15 },
  hourly: { kind: 'hourly', minute: 0 },
  daily: { kind: 'daily', time: '09:00', day: 1 },
  weekdays: { kind: 'weekdays', time: '09:00', day: 1 },
  weekly: { kind: 'weekly', time: '09:00', day: 1 },
  custom: { kind: 'custom' },
};
const control = 'min-h-10 rounded-md border border-field bg-ground px-3';

/** The pattern is stored as cron. The form covers the usual ones, and “Custom” shows the pattern itself. */
export function ScheduleInput({ cron, timezone, onChange }: { cron: string; timezone: string; onChange: (config: { cron: string; timezone: string }) => void }) {
  const [custom, setCustom] = useState(() => read(cron).kind === 'custom');
  const pattern: Pattern = custom ? START.custom : read(cron);
  const set = (next: Pattern) => { if (next.kind !== 'custom') onChange({ cron: write(next), timezone }); };
  return (
    <div className="grid gap-4">
      <div className="flex flex-wrap items-end gap-3">
        <select aria-label="How often" className={control} value={pattern.kind} onChange={(e) => { const kind = e.target.value as Pattern['kind']; setCustom(kind === 'custom'); set(START[kind]); }}>
          <option value="minutes">Every few minutes</option>
          <option value="hourly">Every hour</option>
          <option value="daily">Every day</option>
          <option value="weekdays">Monday to Friday</option>
          <option value="weekly">Every week</option>
          <option value="custom">Custom</option>
        </select>
        {pattern.kind === 'minutes' && (
          <select aria-label="Minutes" className={control} value={pattern.every} onChange={(e) => set({ ...pattern, every: Number(e.target.value) })}>
            {[...new Set([1, 5, 10, 15, 20, 30, pattern.every])].sort((a, b) => a - b).map((n) => <option key={n} value={n}>{n} minutes</option>)}
          </select>
        )}
        {pattern.kind === 'weekly' && (
          <select aria-label="Day" className={control} value={pattern.day} onChange={(e) => set({ ...pattern, day: Number(e.target.value) })}>
            {DAYS.map((d, i) => <option key={d} value={i}>{d}</option>)}
          </select>
        )}
        {'time' in pattern && <input type="time" aria-label="Time" className={control} value={pattern.time} onChange={(e) => { if (e.target.value) set({ ...pattern, time: e.target.value }); }} />}
      </div>
      {pattern.kind === 'hourly' && <Field label="Minute of the hour" type="number" min={0} max={59} value={pattern.minute} onChange={(e) => set({ ...pattern, minute: Math.min(59, Math.max(0, Math.round(Number(e.target.value)))) })} />}
      {pattern.kind === 'custom' && <Field label="Cron pattern" spellCheck={false} value={cron} hint="Minute, hour, day, month and weekday, such as “0 9 1 * *” for 9:00 on the first day of each month." onChange={(e) => onChange({ cron: e.target.value, timezone })} />}
      <Field label="Time zone" list="timezones" spellCheck={false} value={timezone} onChange={(e) => onChange({ cron, timezone: e.target.value })} />
      <datalist id="timezones">{Intl.supportedValuesOf('timeZone').map((z) => <option key={z} value={z} />)}</datalist>
    </div>
  );
}
