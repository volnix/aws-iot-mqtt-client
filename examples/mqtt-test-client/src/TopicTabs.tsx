// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

import Button from "@cloudscape-design/components/button";
import Checkbox from "@cloudscape-design/components/checkbox";
import Container from "@cloudscape-design/components/container";
import Form from "@cloudscape-design/components/form";
import FormField from "@cloudscape-design/components/form-field";
import Input from "@cloudscape-design/components/input";
import SegmentedControl from "@cloudscape-design/components/segmented-control";
import SpaceBetween from "@cloudscape-design/components/space-between";
import Tabs from "@cloudscape-design/components/tabs";
import Textarea from "@cloudscape-design/components/textarea";
import { useState } from "react";

const QOS = [
  { id: "0", text: "QoS 0" },
  { id: "1", text: "QoS 1" },
];

interface Props {
  connected: boolean;
  onSubscribe: (filter: string, qos: number) => string | undefined;
  onPublish: (topic: string, payload: string, qos: number, retain: boolean) => string | undefined;
}

/** Subscribe and publish forms. Each handler returns an error message, if any. */
export default function TopicTabs({ connected, onSubscribe, onPublish }: Props) {
  const [filter, setFilter] = useState("");
  const [subQos, setSubQos] = useState("0");
  const [subError, setSubError] = useState<string>();
  const [topic, setTopic] = useState("");
  const [payload, setPayload] = useState('{\n  "message": "Hello from the WebAssembly client"\n}');
  const [pubQos, setPubQos] = useState("0");
  const [retain, setRetain] = useState(false);
  const [pubError, setPubError] = useState<string>();

  const subscribe = () => setSubError(onSubscribe(filter.trim(), Number(subQos)));
  const publish = () => setPubError(onPublish(topic.trim(), payload, Number(pubQos), retain));

  return (
    <Container>
      <Tabs
        tabs={[
          {
            id: "subscribe",
            label: "Subscribe to a topic",
            content: (
              <Form actions={<Button variant="primary" onClick={subscribe} disabled={!connected || !filter.trim()}>Subscribe</Button>}>
                <SpaceBetween size="m">
                  <FormField label="Topic filter" description="Wildcards: + for one level, # for the rest." errorText={subError}>
                    <Input value={filter} onChange={(e) => setFilter(e.detail.value)} placeholder="sensors/#" />
                  </FormField>
                  <FormField label="Quality of service">
                    <SegmentedControl selectedId={subQos} options={QOS} onChange={(e) => setSubQos(e.detail.selectedId)} />
                  </FormField>
                </SpaceBetween>
              </Form>
            ),
          },
          {
            id: "publish",
            label: "Publish to a topic",
            content: (
              <Form actions={<Button variant="primary" onClick={publish} disabled={!connected || !topic.trim()}>Publish</Button>}>
                <SpaceBetween size="m">
                  <FormField label="Topic name" errorText={pubError}>
                    <Input value={topic} onChange={(e) => setTopic(e.detail.value)} placeholder="sensors/1/telemetry" />
                  </FormField>
                  <FormField label="Message payload">
                    <Textarea value={payload} onChange={(e) => setPayload(e.detail.value)} rows={5} />
                  </FormField>
                  <SpaceBetween direction="horizontal" size="l">
                    <FormField label="Quality of service">
                      <SegmentedControl selectedId={pubQos} options={QOS} onChange={(e) => setPubQos(e.detail.selectedId)} />
                    </FormField>
                    <FormField label="Retain">
                      <Checkbox checked={retain} onChange={(e) => setRetain(e.detail.checked)}>Retain message</Checkbox>
                    </FormField>
                  </SpaceBetween>
                </SpaceBetween>
              </Form>
            ),
          },
        ]}
      />
    </Container>
  );
}
