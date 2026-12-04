// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

import Button from "@cloudscape-design/components/button";
import ColumnLayout from "@cloudscape-design/components/column-layout";
import Container from "@cloudscape-design/components/container";
import ExpandableSection from "@cloudscape-design/components/expandable-section";
import FormField from "@cloudscape-design/components/form-field";
import Header from "@cloudscape-design/components/header";
import Input from "@cloudscape-design/components/input";
import Select from "@cloudscape-design/components/select";
import SpaceBetween from "@cloudscape-design/components/space-between";
import StatusIndicator, { StatusIndicatorProps } from "@cloudscape-design/components/status-indicator";

import type { ConnectionForm } from "./types";

const STATUS: Record<string, [StatusIndicatorProps.Type, string]> = {
  disconnected: ["stopped", "Disconnected"],
  connecting: ["loading", "Connecting"],
  connected: ["success", "Connected"],
  disconnecting: ["loading", "Disconnecting"],
  error: ["error", "Connection error"],
};

const VERSIONS = [
  { value: "V5", label: "MQTT 5" },
  { value: "V311", label: "MQTT 3.1.1" },
];

interface Props {
  form: ConnectionForm;
  onChange: (form: ConnectionForm) => void;
  state: string;
  busy: boolean;
  onConnect: () => void;
  onDisconnect: () => void;
  onFindEndpoint: () => void;
}

export default function ConnectionPanel({ form, onChange, state, busy, onConnect, onDisconnect, onFindEndpoint }: Props) {
  const set = (key: keyof ConnectionForm) => (value: string) => onChange({ ...form, [key]: value });
  const active = state === "connecting" || state === "connected" || state === "disconnecting";
  const [type, label] = STATUS[state] ?? STATUS.disconnected;
  return (
    <Container
      header={
        <Header
          variant="h2"
          description="Connects over MQTT over WebSockets, signed with SigV4 in WebAssembly. Use temporary credentials; they're kept in this page's memory only."
          actions={
            active ? (
              <Button onClick={onDisconnect} disabled={state !== "connected"}>Disconnect</Button>
            ) : (
              <Button variant="primary" onClick={onConnect} loading={busy}>Connect</Button>
            )
          }
        >
          Connection <StatusIndicator type={type}>{label}</StatusIndicator>
        </Header>
      }
    >
      <SpaceBetween size="m">
        <ColumnLayout columns={3}>
          <FormField label="Access key ID">
            <Input value={form.accessKeyId} onChange={(e) => set("accessKeyId")(e.detail.value)} disabled={active} autoComplete={false} />
          </FormField>
          <FormField label="Secret access key">
            <Input type="password" value={form.secretAccessKey} onChange={(e) => set("secretAccessKey")(e.detail.value)} disabled={active} autoComplete={false} />
          </FormField>
          <FormField label="Session token" constraintText="Required for temporary credentials.">
            <Input type="password" value={form.sessionToken} onChange={(e) => set("sessionToken")(e.detail.value)} disabled={active} autoComplete={false} />
          </FormField>
        </ColumnLayout>
        <ColumnLayout columns={3}>
          <FormField label="Region">
            <Input value={form.region} onChange={(e) => set("region")(e.detail.value)} disabled={active} placeholder="us-east-1" />
          </FormField>
          <FormField
            label="Endpoint"
            secondaryControl={<Button onClick={onFindEndpoint} disabled={active || busy}>Find endpoint</Button>}
          >
            <Input value={form.endpoint} onChange={(e) => set("endpoint")(e.detail.value)} disabled={active} placeholder="xxxxxxxx-ats.iot.us-east-1.amazonaws.com" />
          </FormField>
          <FormField label="Client ID">
            <Input value={form.clientId} onChange={(e) => set("clientId")(e.detail.value)} disabled={active} />
          </FormField>
        </ColumnLayout>
        <ExpandableSection headerText="Additional configuration">
          <FormField label="MQTT version">
            <Select
              selectedOption={VERSIONS.find((v) => v.value === form.version)!}
              options={VERSIONS}
              onChange={(e) => onChange({ ...form, version: e.detail.selectedOption.value as ConnectionForm["version"] })}
              disabled={active}
            />
          </FormField>
        </ExpandableSection>
      </SpaceBetween>
    </Container>
  );
}
