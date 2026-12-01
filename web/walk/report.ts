// Named checks that never stop one another, and a line for what the environment allowed.

/** Thrown by a check whose surroundings do not allow it: neither passed nor failed, and said so. */
export class NotTested extends Error {}

export type Report = {
  check(name: string, fn: () => unknown): Promise<boolean>;
  exercised(text: string): void;
  note(text: string): void;
  failures(): string[];
  exitCode(): number;
};

/** `out` is where lines go; a test gives its own. */
export function makeReport(out: (line: string) => void = (line) => console.log(line)): Report {
  const failed: string[] = [];
  return {
    async check(name, fn) {
      const started = performance.now();
      try {
        await fn();
        out(`ok      ${name} (${Math.round(performance.now() - started)} ms)`);
        return true;
      } catch (error) {
        if (error instanceof NotTested) {
          out(`NOT TESTED  ${name}: ${error.message}`);
          return true;
        }
        const reason = error instanceof Error ? error.message : String(error);
        failed.push(name);
        out(`FAILED  ${name} (${Math.round(performance.now() - started)} ms): ${reason}`);
        return false;
      }
    },
    // Only what was actually tried: "H.264 plays in this browser: yes".
    exercised(text) {
      out(`tested  ${text}`);
    },
    note(text) {
      out(`note    ${text}`);
    },
    failures: () => [...failed],
    exitCode: () => (failed.length > 0 ? 1 : 0),
  };
}
