// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// A trimmed-down MQTT test client. All AWS and MQTT work happens in WebAssembly built from
// this repository's Rust crates: AwsSession (iot-aws-js) signs requests and the WebSocket URL
// with the credentials typed here, and connectWebSocket (iot-mqtt-js) runs the MQTT client.
// The page itself has no AWS SDK or MQTT library.

import Alert from "@cloudscape-design/components/alert";
import AppLayout from "@cloudscape-design/components/app-layout";
import ContentLayout from "@cloudscape-design/components/content-layout";
import Header from "@cloudscape-design/components/header";
import SpaceBetween from "@cloudscape-design/components/space-between";
import { useCallback, useEffect, useRef, useState } from "react";

import ConnectionPanel from "./ConnectionPanel";
import Messages from "./Messages";
import PacketLog from "./PacketLog";
import TopicTabs from "./TopicTabs";
import type { ConnectionForm, Message, PacketEntry, Subscription } from "./types";
import {
  AwsSession,
  connectWebSocket,
  loadWasm,
  type ApiLogEntry,
  type MqttSession,
  type MqttSessionEvent,
} from "./wasm";

const MAX_MESSAGES = 200;
const MAX_LOG = 500;

/** A thrown value's message, plus the suggested fix the WebAssembly errors carry. */
function describe(error: unknown): string {
  if (error instanceof Error) {
    const action = (error as Error & { action?: string }).action;
    return action ? `${error.message}. ${action}` : error.message;
  }
  return String(error);
}

export default function App() {
  const [form, setForm] = useState<ConnectionForm>({
    accessKeyId: "",
    secretAccessKey: "",
    sessionToken: "",
    region: "us-east-1",
    endpoint: "",
    clientId: `web-${Math.random().toString(36).slice(2, 10)}`,
    version: "V5",
  });
  const [state, setState] = useState("disconnected");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [subscriptions, setSubscriptions] = useState<Subscription[]>([]);
  const [messages, setMessages] = useState<Message[]>([]);
  const [log, setLog] = useState<PacketEntry[]>([]);
  const mqtt = useRef<MqttSession | null>(null);
  const subscriptionsRef = useRef(subscriptions);
  subscriptionsRef.current = subscriptions;
  const nextId = useRef(0);

  useEffect(() => () => mqtt.current?.disconnect(), []);

  const addLog = useCallback((entry: Omit<PacketEntry, "id">) => {
    setLog((old) => [{ ...entry, id: nextId.current++ }, ...old].slice(0, MAX_LOG));
  }, []);

  const openAws = useCallback(async () => {
    await loadWasm();
    const credentials = {
      access_key_id: form.accessKeyId.trim(),
      secret_access_key: form.secretAccessKey.trim(),
      session_token: form.sessionToken.trim() || undefined,
    };
    return AwsSession.open(credentials, form.region.trim(), (entry: ApiLogEntry) => addLog(entry));
  }, [form, addLog]);

  const onEvent = useCallback(
    (event: MqttSessionEvent) => {
      if (event.type === "state") {
        setState(event.state);
        if (event.error) setError(`${event.error.message}${event.error.action ? `. ${event.error.action}` : ""}`);
        if (event.state === "connected") {
          // Subscriptions don't outlast a clean session: subscribe again after reconnecting.
          for (const s of subscriptionsRef.current) mqtt.current?.subscribe(s.filter, s.qos);
        }
      } else if (event.type === "packet") {
        addLog(event);
      } else {
        const message: Message = {
          id: nextId.current++,
          time: event.time,
          topic: event.topic,
          text: event.text,
          size: event.payload.length,
          qos: event.qos,
          retain: event.retain,
          userProperties: event.user_properties,
        };
        setMessages((old) => [message, ...old].slice(0, MAX_MESSAGES));
      }
    },
    [addLog],
  );

  const connect = async () => {
    setError(undefined);
    setBusy(true);
    try {
      const aws = await openAws();
      const url = await aws.mqttWebSocketUrl(form.endpoint.trim());
      aws.free();
      mqtt.current?.free();
      mqtt.current = connectWebSocket(url, { client_id: form.clientId.trim(), version: form.version }, onEvent);
    } catch (e) {
      setError(describe(e));
    } finally {
      setBusy(false);
    }
  };

  const findEndpoint = async () => {
    setError(undefined);
    setBusy(true);
    try {
      const aws = await openAws();
      const { endpoints } = await aws.listDataEndpoints();
      aws.free();
      const endpoint = endpoints.find((e) => e.is_default) ?? endpoints[0];
      if (endpoint) setForm((f) => ({ ...f, endpoint: endpoint.domain_name }));
    } catch (e) {
      setError(`Couldn't look up the endpoint (${describe(e)}). Type it instead: it's on the AWS IoT console's Settings page.`);
    } finally {
      setBusy(false);
    }
  };

  const subscribe = (filter: string, qos: number) => {
    if (subscriptions.some((s) => s.filter === filter)) return `Already subscribed to ${filter}`;
    try {
      mqtt.current?.subscribe(filter, qos);
      setSubscriptions((old) => [...old, { filter, qos }]);
      return undefined;
    } catch (e) {
      return describe(e);
    }
  };

  const unsubscribe = (filter: string) => {
    try {
      mqtt.current?.unsubscribe(filter);
    } catch {
      // Not connected: just forget it.
    }
    setSubscriptions((old) => old.filter((s) => s.filter !== filter));
  };

  const publish = (topic: string, payload: string, qos: number, retain: boolean) => {
    try {
      mqtt.current?.publish(topic, payload, qos, retain);
      return undefined;
    } catch (e) {
      return describe(e);
    }
  };

  return (
    <AppLayout
      navigationHide
      toolsHide
      content={
        <ContentLayout
          header={
            <Header variant="h1" description="A trimmed-down MQTT test client. The AWS and MQTT logic is Rust, compiled to WebAssembly.">
              MQTT test client
            </Header>
          }
        >
          <SpaceBetween size="l">
            {error && (
              <Alert type="error" dismissible onDismiss={() => setError(undefined)} header="Something went wrong">
                {error}
              </Alert>
            )}
            <ConnectionPanel
              form={form}
              onChange={setForm}
              state={state}
              busy={busy}
              onConnect={connect}
              onDisconnect={() => mqtt.current?.disconnect()}
              onFindEndpoint={findEndpoint}
            />
            <TopicTabs connected={state === "connected"} onSubscribe={subscribe} onPublish={publish} />
            <Messages subscriptions={subscriptions} messages={messages} onUnsubscribe={unsubscribe} onClear={() => setMessages([])} />
            <PacketLog entries={log} />
          </SpaceBetween>
        </ContentLayout>
      }
    />
  );
}
