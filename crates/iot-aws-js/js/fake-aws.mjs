// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// A fake global fetch that answers like AWS IoT and STS, for tests. Nothing leaves the process.

const ACCOUNT = "123456789012";

const json = (body, status = 200, headers = {}) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "x-amzn-requestid": "fake-1", ...headers },
  });

const routes = [
  ["POST", /^https:\/\/sts\./, () =>
    new Response(
      `<GetCallerIdentityResponse xmlns="https://sts.amazonaws.com/doc/2011-06-15/">
         <GetCallerIdentityResult><Arn>arn:aws:iam::${ACCOUNT}:role/Dev</Arn>
         <UserId>AIDEXAMPLE</UserId><Account>${ACCOUNT}</Account></GetCallerIdentityResult>
         <ResponseMetadata><RequestId>sts-1</RequestId></ResponseMetadata>
       </GetCallerIdentityResponse>`,
      { status: 200, headers: { "content-type": "text/xml" } })],
  ["GET", /\/endpoint\?/, () => json({ endpointAddress: "abc-ats.iot.us-east-1.amazonaws.com" })],
  ["GET", /\/domainConfigurations(\?|$)/, () => json({ domainConfigurations: [] })],
  ["GET", /\/things(\?|$)/, () => json({
    things: [
      { thingName: "sensor-2" },
      { thingName: "sensor-1", thingTypeName: "Sensor", attributes: { location: "Seattle" } },
    ],
    nextToken: "more",
  })],
  ["GET", /\/things\/missing$/, () =>
    json({ message: "Thing missing cannot be found." }, 404, { "x-amzn-errortype": "ResourceNotFoundException" })],
  ["GET", /\/things\/sensor-1$/, () => json({ thingName: "sensor-1", thingArn: `arn:aws:iot:us-east-1:${ACCOUNT}:thing/sensor-1` })],
  ["GET", /\/connections\/sensor-1\/subscriptions/, () => json({
    subscriptions: [{ topicFilter: "z/#", qos: 1 }, { topicFilter: "a/+", qos: 0 }],
  })],
  ["GET", /\/connections\/sensor-1(\?|$)/, () => json({
    clientId: "sensor-1", thingName: "sensor-1", connected: true, cleanSession: false,
    keepAliveDuration: 30, sessionExpiry: 3600, connectedSince: 1700000000000,
    sourceIp: "203.0.113.5", sourcePort: 51234, targetIp: "198.51.100.7",
  })],
  ["GET", /\/policies(\?|$)/, () => json({ policies: [{ policyName: "b" }, { policyName: "a" }] })],
  ["GET", /\/policies\/a$/, () => json({ policyName: "a", defaultVersionId: "1", policyDocument: '{"Version":"2012-10-17","Statement":[]}' })],
  ["POST", /\/policies\/new-policy$/, () => json({ policyName: "new-policy", policyArn: `arn:aws:iot:us-east-1:${ACCOUNT}:policy/new-policy` })],
  ["POST", /\/keys-and-certificate/, () => json({
    certificateArn: `arn:aws:iot:us-east-1:${ACCOUNT}:cert/abc123`,
    certificateId: "abc123",
    certificatePem: "-----BEGIN CERTIFICATE-----\nAAEC\n-----END CERTIFICATE-----\n",
    keyPair: { PublicKey: "PUBLIC", PrivateKey: "-----BEGIN RSA PRIVATE KEY-----\nNOT-REAL\n-----END RSA PRIVATE KEY-----\n" },
  })],
  ["PUT", /\/target-policies\//, () => json({})],
  ["PUT", /\/things\/sensor-1\/principals/, () => json({})],
];

/** Installs the fake and returns the requests it receives. */
export function installFakeAws() {
  const requests = [];
  globalThis.fetch = async (request) => {
    const entry = {
      method: request.method,
      url: request.url,
      authorization: request.headers.get("authorization") || "",
      token: request.headers.get("x-amz-security-token") || "",
    };
    requests.push(entry);
    const route = routes.find(([method, pattern]) => method === request.method && pattern.test(request.url));
    if (!route) return json({ message: `no fake for ${request.method} ${request.url}` }, 400, { "x-amzn-errortype": "InvalidRequestException" });
    return route[2]();
  };
  return requests;
}
