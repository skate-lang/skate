# @skate.http.status

```sk8
import @skate.http.status [Status];
```

Needs no [permissions](../../tools/permissions.md).

HTTP status codes by name, as associated constants on [`Status`](#Status):
`response.setStatus(Status.notImplemented)`. They're plain `integer`s,
so any other code works too. The standard codes (RFC 9110, and 429
from RFC 6585) are named after their reason phrases.
`import @skate.http.status [Status];`

**On this page:** [Types](#types)

**All names:** [`Status`](#Status) · [`Status.accepted`](#Status.accepted) · [`Status.badGateway`](#Status.badGateway) · [`Status.badRequest`](#Status.badRequest) · [`Status.conflict`](#Status.conflict) · [`Status.contentTooLarge`](#Status.contentTooLarge) · [`Status.continue`](#Status.continue) · [`Status.created`](#Status.created) · [`Status.expectationFailed`](#Status.expectationFailed) · [`Status.forbidden`](#Status.forbidden) · [`Status.found`](#Status.found) · [`Status.gatewayTimeout`](#Status.gatewayTimeout) · [`Status.gone`](#Status.gone) · [`Status.httpVersionNotSupported`](#Status.httpVersionNotSupported) · [`Status.internalServerError`](#Status.internalServerError) · [`Status.lengthRequired`](#Status.lengthRequired) · [`Status.methodNotAllowed`](#Status.methodNotAllowed) · [`Status.misdirectedRequest`](#Status.misdirectedRequest) · [`Status.movedPermanently`](#Status.movedPermanently) · [`Status.multipleChoices`](#Status.multipleChoices) · [`Status.noContent`](#Status.noContent) · [`Status.nonAuthoritativeInformation`](#Status.nonAuthoritativeInformation) · [`Status.notAcceptable`](#Status.notAcceptable) · [`Status.notFound`](#Status.notFound) · [`Status.notImplemented`](#Status.notImplemented) · [`Status.notModified`](#Status.notModified) · [`Status.ok`](#Status.ok) · [`Status.partialContent`](#Status.partialContent) · [`Status.paymentRequired`](#Status.paymentRequired) · [`Status.permanentRedirect`](#Status.permanentRedirect) · [`Status.preconditionFailed`](#Status.preconditionFailed) · [`Status.proxyAuthenticationRequired`](#Status.proxyAuthenticationRequired) · [`Status.rangeNotSatisfiable`](#Status.rangeNotSatisfiable) · [`Status.requestTimeout`](#Status.requestTimeout) · [`Status.resetContent`](#Status.resetContent) · [`Status.seeOther`](#Status.seeOther) · [`Status.serviceUnavailable`](#Status.serviceUnavailable) · [`Status.switchingProtocols`](#Status.switchingProtocols) · [`Status.temporaryRedirect`](#Status.temporaryRedirect) · [`Status.tooManyRequests`](#Status.tooManyRequests) · [`Status.unauthorized`](#Status.unauthorized) · [`Status.unprocessableContent`](#Status.unprocessableContent) · [`Status.unsupportedMediaType`](#Status.unsupportedMediaType) · [`Status.upgradeRequired`](#Status.upgradeRequired) · [`Status.uriTooLong`](#Status.uriTooLong)

A client error from [`@skate.http`](../http.md) carries its own status: a `NotFound`
is a 404, and `response.answer(failed)` sends it. So a handler names a
code only when it answers with one that no error gives.

## Types {#types}

### Status {#Status}

```sk8
type Status = integer
```

A status code, as `response.setStatus` takes one: a plain `integer`,
with the standard codes as its associated constants.

#### Status.continue {#Status.continue}

```sk8
constant Status.continue
```

#### Status.switchingProtocols {#Status.switchingProtocols}

```sk8
constant Status.switchingProtocols
```

#### Status.ok {#Status.ok}

```sk8
constant Status.ok
```

#### Status.created {#Status.created}

```sk8
constant Status.created
```

#### Status.accepted {#Status.accepted}

```sk8
constant Status.accepted
```

#### Status.nonAuthoritativeInformation {#Status.nonAuthoritativeInformation}

```sk8
constant Status.nonAuthoritativeInformation
```

#### Status.noContent {#Status.noContent}

```sk8
constant Status.noContent
```

#### Status.resetContent {#Status.resetContent}

```sk8
constant Status.resetContent
```

#### Status.partialContent {#Status.partialContent}

```sk8
constant Status.partialContent
```

#### Status.multipleChoices {#Status.multipleChoices}

```sk8
constant Status.multipleChoices
```

#### Status.movedPermanently {#Status.movedPermanently}

```sk8
constant Status.movedPermanently
```

#### Status.found {#Status.found}

```sk8
constant Status.found
```

#### Status.seeOther {#Status.seeOther}

```sk8
constant Status.seeOther
```

#### Status.notModified {#Status.notModified}

```sk8
constant Status.notModified: integer
```

#### Status.temporaryRedirect {#Status.temporaryRedirect}

```sk8
constant Status.temporaryRedirect
```

#### Status.permanentRedirect {#Status.permanentRedirect}

```sk8
constant Status.permanentRedirect
```

#### Status.badRequest {#Status.badRequest}

```sk8
constant Status.badRequest: integer
```

#### Status.unauthorized {#Status.unauthorized}

```sk8
constant Status.unauthorized
```

#### Status.paymentRequired {#Status.paymentRequired}

```sk8
constant Status.paymentRequired
```

#### Status.forbidden {#Status.forbidden}

```sk8
constant Status.forbidden: integer
```

#### Status.notFound {#Status.notFound}

```sk8
constant Status.notFound: integer
```

#### Status.methodNotAllowed {#Status.methodNotAllowed}

```sk8
constant Status.methodNotAllowed: integer
```

#### Status.notAcceptable {#Status.notAcceptable}

```sk8
constant Status.notAcceptable
```

#### Status.proxyAuthenticationRequired {#Status.proxyAuthenticationRequired}

```sk8
constant Status.proxyAuthenticationRequired
```

#### Status.requestTimeout {#Status.requestTimeout}

```sk8
constant Status.requestTimeout
```

#### Status.conflict {#Status.conflict}

```sk8
constant Status.conflict: integer
```

#### Status.gone {#Status.gone}

```sk8
constant Status.gone
```

#### Status.lengthRequired {#Status.lengthRequired}

```sk8
constant Status.lengthRequired
```

#### Status.preconditionFailed {#Status.preconditionFailed}

```sk8
constant Status.preconditionFailed
```

#### Status.contentTooLarge {#Status.contentTooLarge}

```sk8
constant Status.contentTooLarge
```

#### Status.uriTooLong {#Status.uriTooLong}

```sk8
constant Status.uriTooLong
```

#### Status.unsupportedMediaType {#Status.unsupportedMediaType}

```sk8
constant Status.unsupportedMediaType: integer
```

#### Status.rangeNotSatisfiable {#Status.rangeNotSatisfiable}

```sk8
constant Status.rangeNotSatisfiable
```

#### Status.expectationFailed {#Status.expectationFailed}

```sk8
constant Status.expectationFailed
```

#### Status.misdirectedRequest {#Status.misdirectedRequest}

```sk8
constant Status.misdirectedRequest
```

#### Status.unprocessableContent {#Status.unprocessableContent}

```sk8
constant Status.unprocessableContent: integer
```

#### Status.upgradeRequired {#Status.upgradeRequired}

```sk8
constant Status.upgradeRequired: integer
```

#### Status.tooManyRequests {#Status.tooManyRequests}

```sk8
constant Status.tooManyRequests: integer
```

#### Status.internalServerError {#Status.internalServerError}

```sk8
constant Status.internalServerError: integer
```

#### Status.notImplemented {#Status.notImplemented}

```sk8
constant Status.notImplemented
```

#### Status.badGateway {#Status.badGateway}

```sk8
constant Status.badGateway
```

#### Status.serviceUnavailable {#Status.serviceUnavailable}

```sk8
constant Status.serviceUnavailable
```

#### Status.gatewayTimeout {#Status.gatewayTimeout}

```sk8
constant Status.gatewayTimeout
```

#### Status.httpVersionNotSupported {#Status.httpVersionNotSupported}

```sk8
constant Status.httpVersionNotSupported
```

Source: `packages/skate/http/status.sk8`
