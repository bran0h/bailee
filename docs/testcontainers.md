# Testing with Testcontainers

Start a fresh bailee per test run with [Testcontainers](https://testcontainers.com), point your app's SMTP settings at it, then use the API to wait for the email and pull out codes and links.

The API calls used below:

| Call | What it does |
|---|---|
| `GET /api/messages/latest?to=…&wait=10s` | Newest message to that recipient; waits up to 10 s for one to arrive (404 if none) |
| `GET /api/messages/{id}/codes` | Verification codes (4–8 digits) in the body; `first` is the first one. Add `?pattern=` for your own regex |
| `GET /api/messages/{id}/links` | Links and images, with anchor and alt text |
| `GET /api/messages/{id}/deliverability` | DKIM result and spam score |
| `DELETE /api/messages` | Delete everything, e.g. between tests |

Pin the image to a version (`ghcr.io/bran0h/bailee:0.1`) so CI doesn't change under you.

## Node.js

```js
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { GenericContainer, Wait } from 'testcontainers'
import nodemailer from 'nodemailer'

let bailee, api, smtp

before(async () => {
  bailee = await new GenericContainer('ghcr.io/bran0h/bailee:0.1')
    .withExposedPorts(1025, 8025)
    .withWaitStrategy(Wait.forHttp('/healthz', 8025))
    .start()
  smtp = { host: bailee.getHost(), port: bailee.getMappedPort(1025) }
  api = `http://${bailee.getHost()}:${bailee.getMappedPort(8025)}`
})

after(() => bailee?.stop())

test('sign-up sends a verification code', async () => {
  // Stands in for your app: point its SMTP settings at `smtp`.
  await nodemailer.createTransport(smtp).sendMail({
    from: 'app@example.com',
    to: 'jane@example.com',
    subject: 'Your code',
    text: 'Your verification code is 482913. Confirm at https://app.example.com/verify?t=abc',
  })

  // Wait up to 10 s for the email, then pull the code and link out of it.
  const mail = await fetch(`${api}/api/messages/latest?to=jane@example.com&wait=10s`).then(r => r.json())
  assert.equal(mail.subject, 'Your code')

  const { first: code } = await fetch(`${api}/api/messages/${mail.id}/codes`).then(r => r.json())
  assert.equal(code, '482913')

  const links = await fetch(`${api}/api/messages/${mail.id}/links`).then(r => r.json())
  assert.equal(links[0].url, 'https://app.example.com/verify?t=abc')
})
```

`npm install -D testcontainers nodemailer`, then `node --test`.

## Python

```python
import smtplib
from email.message import EmailMessage

import requests
from testcontainers.core.container import DockerContainer
from testcontainers.core.wait_strategies import HttpWaitStrategy


def test_signup_sends_code():
    with (
        DockerContainer("ghcr.io/bran0h/bailee:0.1")
        .with_exposed_ports(1025, 8025)
        .waiting_for(HttpWaitStrategy(8025, "/healthz"))
    ) as bailee:
        host = bailee.get_container_host_ip()
        smtp_port = int(bailee.get_exposed_port(1025))
        api = f"http://{host}:{bailee.get_exposed_port(8025)}"

        # Stands in for your app: point its SMTP settings at host:smtp_port.
        msg = EmailMessage()
        msg["From"], msg["To"], msg["Subject"] = "app@example.com", "jane@example.com", "Your code"
        msg.set_content("Your verification code is 482913.")
        with smtplib.SMTP(host, smtp_port) as s:
            s.send_message(msg)

        mail = requests.get(f"{api}/api/messages/latest", params={"to": "jane@example.com", "wait": "10s"}).json()
        assert mail["subject"] == "Your code"
        code = requests.get(f"{api}/api/messages/{mail['id']}/codes").json()["first"]
        assert code == "482913"
```

`pip install testcontainers requests`, then `pytest`.

## Go

Not run in bailee's CI; adapt as needed.

```go
req := testcontainers.ContainerRequest{
	Image:        "ghcr.io/bran0h/bailee:0.1",
	ExposedPorts: []string{"1025/tcp", "8025/tcp"},
	WaitingFor:   wait.ForHTTP("/healthz").WithPort("8025/tcp"),
}
bailee, err := testcontainers.GenericContainer(ctx, testcontainers.GenericContainerRequest{
	ContainerRequest: req,
	Started:          true,
})
if err != nil {
	t.Fatal(err)
}
t.Cleanup(func() { _ = bailee.Terminate(ctx) })

host, _ := bailee.Host(ctx)
smtpPort, _ := bailee.MappedPort(ctx, "1025")
httpPort, _ := bailee.MappedPort(ctx, "8025")
// Point your app at host:smtpPort, then:
// GET http://host:httpPort/api/messages/latest?to=jane@example.com&wait=10s
```

## Java (JUnit 5)

Not run in bailee's CI; adapt as needed.

```java
@Container
static GenericContainer<?> bailee = new GenericContainer<>("ghcr.io/bran0h/bailee:0.1")
    .withExposedPorts(1025, 8025)
    .waitingFor(Wait.forHttp("/healthz").forPort(8025));

@DynamicPropertySource
static void mail(DynamicPropertyRegistry registry) {  // Spring Boot
    registry.add("spring.mail.host", bailee::getHost);
    registry.add("spring.mail.port", () -> bailee.getMappedPort(1025));
}

// GET "http://" + bailee.getHost() + ":" + bailee.getMappedPort(8025)
//     + "/api/messages/latest?to=jane@example.com&wait=10s"
```

## Docker Compose in CI

Without Testcontainers, run bailee as a service next to your app:

```yaml
services:
  mail:
    image: ghcr.io/bran0h/bailee:0.1
    ports: ["1025:1025", "8025:8025"]
```
