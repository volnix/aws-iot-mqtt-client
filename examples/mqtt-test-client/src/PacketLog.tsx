// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

import ExpandableSection from "@cloudscape-design/components/expandable-section";
import Table from "@cloudscape-design/components/table";

import type { PacketEntry } from "./types";

/** Every MQTT packet and AWS API call, as the WebAssembly modules report them. */
export default function PacketLog({ entries }: { entries: PacketEntry[] }) {
  return (
    <ExpandableSection variant="container" headerText="Packet and API log" headerCounter={`(${entries.length})`}>
      <Table
        variant="embedded"
        items={entries}
        trackBy="id"
        empty="Nothing logged yet."
        columnDefinitions={[
          { id: "time", header: "Time", cell: (e) => new Date(e.time).toLocaleTimeString(), width: 120 },
          { id: "direction", header: "", cell: (e) => (e.direction === "Sent" ? "→" : "←"), width: 40 },
          { id: "kind", header: "Packet", cell: (e) => e.kind, width: 160 },
          { id: "details", header: "Details", cell: (e) => e.details },
        ]}
      />
    </ExpandableSection>
  );
}
