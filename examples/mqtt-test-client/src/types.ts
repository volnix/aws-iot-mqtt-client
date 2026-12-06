// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

export interface Subscription {
  filter: string;
  qos: number;
}

export interface Message {
  id: number;
  time: string;
  topic: string;
  text?: string;
  size: number;
  qos: number;
  retain: boolean;
  userProperties: [string, string][];
}

export interface PacketEntry {
  id: number;
  time: string;
  direction: string;
  kind: string;
  details: string;
}

/** What the user types to connect. Credentials stay in memory; nothing is stored. */
export interface ConnectionForm {
  accessKeyId: string;
  secretAccessKey: string;
  sessionToken: string;
  region: string;
  endpoint: string;
  clientId: string;
  version: "V5" | "V311";
}
