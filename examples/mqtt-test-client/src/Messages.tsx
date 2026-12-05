// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

import Badge from "@cloudscape-design/components/badge";
import Box from "@cloudscape-design/components/box";
import Button from "@cloudscape-design/components/button";
import Container from "@cloudscape-design/components/container";
import Grid from "@cloudscape-design/components/grid";
import Header from "@cloudscape-design/components/header";
import SpaceBetween from "@cloudscape-design/components/space-between";

import type { Message, Subscription } from "./types";

interface Props {
  subscriptions: Subscription[];
  messages: Message[];
  onUnsubscribe: (filter: string) => void;
  onClear: () => void;
}

function pretty(text?: string): string {
  if (text === undefined) return "(binary payload)";
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

export default function Messages({ subscriptions, messages, onUnsubscribe, onClear }: Props) {
  return (
    <Grid gridDefinition={[{ colspan: { default: 12, s: 4 } }, { colspan: { default: 12, s: 8 } }]}>
      <Container header={<Header variant="h3" counter={`(${subscriptions.length})`}>Subscriptions</Header>}>
        {subscriptions.length === 0 ? (
          <Box color="text-status-inactive">No subscriptions</Box>
        ) : (
          <SpaceBetween size="xs">
            {subscriptions.map((s) => (
              <SpaceBetween key={s.filter} direction="horizontal" size="xs" alignItems="center">
                <Box fontWeight="bold">{s.filter}</Box>
                <Badge>QoS {s.qos}</Badge>
                <Button variant="inline-icon" iconName="close" ariaLabel={`Unsubscribe from ${s.filter}`} onClick={() => onUnsubscribe(s.filter)} />
              </SpaceBetween>
            ))}
          </SpaceBetween>
        )}
      </Container>
      <Container
        header={
          <Header variant="h3" counter={`(${messages.length})`} actions={<Button onClick={onClear} disabled={messages.length === 0}>Clear</Button>}>
            Messages
          </Header>
        }
      >
        {messages.length === 0 ? (
          <Box color="text-status-inactive">Messages on subscribed topics appear here.</Box>
        ) : (
          <SpaceBetween size="s">
            {messages.map((m) => (
              <Container
                key={m.id}
                header={
                  <Header
                    variant="h3"
                    description={`${new Date(m.time).toLocaleString()} · QoS ${m.qos}${m.retain ? " · retained" : ""} · ${m.size} bytes`}
                  >
                    {m.topic}
                  </Header>
                }
              >
                <Box variant="code">
                  <pre style={{ margin: 0, whiteSpace: "pre-wrap" }}>{pretty(m.text)}</pre>
                </Box>
                {m.userProperties.length > 0 && (
                  <Box variant="small">User properties: {m.userProperties.map(([k, v]) => `${k}=${v}`).join(", ")}</Box>
                )}
              </Container>
            ))}
          </SpaceBetween>
        )}
      </Container>
    </Grid>
  );
}
