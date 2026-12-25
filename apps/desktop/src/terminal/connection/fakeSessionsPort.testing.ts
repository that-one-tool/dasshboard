/** Test fakes of the backend and terminal behind a `TerminalConnection`. */

import type { ErrorCode, OutputChunk, SessionLatencyEvent, SessionStatus, SessionStatusEvent } from "../../ipc";
import type { SessionTerminal } from "./terminalConnection";
import type { SessionsPort } from "./sessionsPort";

export interface PendingConnect {
  sessionId: string;
  deviceId: string;
  cols: number;
  rows: number;
  recordTo?: string;
  resolve: () => void;
  reject: (error: unknown) => void;
}

/** The backend, scripted by each test: connects wait until resolved. */
export class FakeSessions implements SessionsPort {
  readonly connects: PendingConnect[] = [];
  readonly closed: string[] = [];
  readonly written: Array<[string, string]> = [];
  readonly resized: Array<[string, number, number]> = [];
  readonly reads: Array<{ sessionId: string; from: number; reply: (chunk: OutputChunk) => void }> = [];
  writeReply: () => Promise<void> = async () => {};
  disconnectReply: () => Promise<void> = async () => {};
  listening = false;
  private handler: ((event: SessionStatusEvent) => void) | null = null;
  private latencyHandler: ((event: SessionLatencyEvent) => void) | null = null;
  listeningToLatency = false;
  private count = 0;

  newSessionId(): string {
    this.count += 1;
    return `s${this.count}`;
  }

  connect(sessionId: string, deviceId: string, cols: number, rows: number, recordTo?: string): Promise<string> {
    return new Promise((resolve, reject) => {
      this.connects.push({ sessionId, deviceId, cols, rows, recordTo, resolve: () => resolve(sessionId), reject });
    });
  }

  disconnect(sessionId: string): Promise<void> {
    this.closed.push(sessionId);
    return this.disconnectReply();
  }

  readOutput(sessionId: string, from: number): Promise<OutputChunk> {
    return new Promise((reply) => this.reads.push({ sessionId, from, reply }));
  }

  writeStdin(sessionId: string, data: string): Promise<void> {
    this.written.push([sessionId, data]);
    return this.writeReply();
  }

  async writeStdinBinary(sessionId: string, data: string): Promise<void> {
    this.written.push([sessionId, `binary:${data}`]);
  }

  async resizePty(sessionId: string, cols: number, rows: number): Promise<void> {
    this.resized.push([sessionId, cols, rows]);
  }

  async onSessionStatus(handler: (event: SessionStatusEvent) => void): Promise<() => void> {
    this.handler = handler;
    this.listening = true;
    return () => {
      this.listening = false;
      this.handler = null;
    };
  }

  async onSessionLatency(handler: (event: SessionLatencyEvent) => void): Promise<() => void> {
    this.latencyHandler = handler;
    this.listeningToLatency = true;
    return () => {
      this.listeningToLatency = false;
      this.latencyHandler = null;
    };
  }

  latency(sessionId: string, latencyMs: number): void {
    this.latencyHandler?.({ sessionId, latencyMs });
  }

  status(sessionId: string, status: SessionStatus, message?: string, code?: ErrorCode): void {
    this.handler?.({ sessionId, status, message, code });
  }

  last(): PendingConnect {
    const pending = this.connects.at(-1);
    if (!pending) throw new Error("test: no connect");
    return pending;
  }
}

export class FakeTerminal implements SessionTerminal {
  cols = 80;
  rows = 24;
  readonly shown: string[] = [];

  async write(bytes: Uint8Array): Promise<void> {
    this.shown.push(new TextDecoder().decode(bytes));
  }
}
