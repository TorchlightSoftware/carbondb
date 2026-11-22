# Oplog examples

Each block is one log, named by its channel and the name the channel gives the service, such as `personal:alice [channel]`, with its ops in the order they run. Every service has a log of its own, in its own space, and replicates as itself. `[@carbon]` runs only on this device and never replicates: its ops go in a local log, the `system` log for calls on the system handle, and a channel's own local log, such as `personal:alice (local)`, for calls on that channel's handle. Only `[@carbon]` creates spaces; what it does in a channel it does by calls made as effects, and each such call is an op in the log of the service it reaches. Effects and steps an op takes are noted after `->`. Identities in manage lists, such as `identity:alice`, stand for the identity's id, and `signed` for a signature by the op's device key, which only `[@carbon]` makes.

## Alice creates an identity and a company

The identity's own channel holds only its `[identity]` and its one ref, to the personal channel, and is sealed once founded. Everything else, including the company's ref, hangs from the personal channel.

```
system
  POST [@carbon]/identity {slug:'alice', device:'Pixel9', services:['contacts']}   # generates the key pair; creates the spaces of identity:alice's [channel] and [identity], personal:alice's [channel] and [contacts]; -> each call below in identity:alice and personal:alice

identity:alice [channel]
  POST [channel]/origin {kind:'identity', name:'alice', manage:[identity:alice]}
  POST [channel]/services {name:'identity', space, package:'identity', version, calls, signature:signed}   # names the [identity] the core created
  POST [channel]/ref {channel:personal:alice, kind:'personal', name:'alice', slug:'alice'}
  POST [channel]/seal                                                        # last: every later POST here is refused

identity:alice [identity]
  POST [identity]/origin {device:'asdf942', name:'Pixel9', tags:['manage']}  # the identity's id is derived from this call's device key

personal:alice [channel]
  POST [channel]/origin {kind:'personal', name:'alice', manage:[identity:alice]}
  POST [channel]/services {name:'contacts', space, package:'contacts', version, calls, signature:signed}
  POST [channel]/ref {channel:company:foo-corp, kind:'company', name:'FooCorp'}

personal:alice (local)
  POST [@carbon]/channel {kind:'company', name:'FooCorp'}                    # creates company:foo-corp's [channel]; -> the ref in personal:alice, then its origin

company:foo-corp (local)
  POST [@carbon]/services {name:'identity', package:'roles'}                 # the app's role service, named [identity] in this channel; creates its space; -> names it in company:foo-corp
  POST [@carbon]/services {name:'chat'}
  POST [@carbon]/services {name:'books'}

company:foo-corp [channel]
  POST [channel]/origin {kind:'company', name:'FooCorp', manage:[identity:alice]}
  POST [channel]/services {name:'identity', space, package:'roles', version, calls, signature:signed}
  POST [channel]/services {name:'chat', space, package:'chat', version, calls, signature:signed}
  POST [channel]/services {name:'books', space, package:'books', version, calls, signature:signed}
```

## Alice creates the teams

Each team is created from FooCorp's handle, so its ref is written in FooCorp's `[channel]` and needs `manage` there; if that is refused, the `[@carbon]` op fails and the core deletes the space it created.

```
company:foo-corp (local)
  POST [@carbon]/channel {kind:'team', name:'Sales', manage:[company:foo-corp], cascade:['remove','delete']}        # creates team:sales's [channel]; -> the ref here, then its origin
  POST [@carbon]/channel {kind:'team', name:'Marketing', manage:[company:foo-corp], cascade:['remove','delete']}
  POST [@carbon]/channel {kind:'team', name:'Service', manage:[company:foo-corp], cascade:['remove','delete']}

company:foo-corp [channel]
  POST [channel]/ref {channel:team:sales, kind:'team', name:'Sales', cascade:['remove','delete']}
  POST [channel]/ref {channel:team:marketing, kind:'team', name:'Marketing', cascade:['remove','delete']}
  POST [channel]/ref {channel:team:service, kind:'team', name:'Service', cascade:['remove','delete']}

team:sales [channel]
  POST [channel]/origin {kind:'team', name:'Sales', manage:[company:foo-corp]}
  POST [channel]/services {name:'crm', space, package:'crm', version, calls, signature:signed}   # from POST [@carbon]/services {name:'crm'} in team:sales (local)

team:marketing [channel]
  POST [channel]/origin {kind:'team', name:'Marketing', manage:[company:foo-corp]}
  POST [channel]/services {name:'website', ...}
  POST [channel]/services {name:'sms', ...}
  POST [channel]/services {name:'automation', ...}

team:service [channel]
  POST [channel]/origin {kind:'team', name:'Service', manage:[company:foo-corp]}
  POST [channel]/services {name:'worklog', ...}
```

## Alice adds members

Being added to a team does not add someone to the company, so each person is invited to both. Tom is shown; Sally joins FooCorp and Marketing, and Hank and Forest join FooCorp and Service, the same way. Single-node, these fail with `501 SINGLE_NODE`.

```
company:foo-corp [channel]
  POST [channel]/invite {contact:'tom', access:'write'}     # -> answers {invitation, code, expires}; only this device answers the code, once; any medium may carry it

team:sales [channel]
  POST [channel]/invite {contact:'tom', access:'write'}     # -> another invitation
```

## Tom starts from zero and joins

Tom's personal channel holds a ref to FooCorp only. He reaches Sales by looking in FooCorp, because his access comes through FooCorp, so nothing about Sales goes in his personal channel.

```
system
  POST [@carbon]/identity {slug:'tom', device:'TomPhone'}   # generates the key pair; creates the spaces, then each call below

identity:tom [channel]
  POST [channel]/origin {kind:'identity', name:'tom', manage:[identity:tom]}
  POST [channel]/services {name:'list', space, package:'list', version, calls, signature:signed}
  POST [channel]/services {name:'identity', space, package:'identity', version, calls:['list'], signature:signed}
  POST [channel]/ref {channel:personal:tom, kind:'personal', name:'tom', slug:'tom'}
  POST [channel]/seal

identity:tom [identity]
  POST [identity]/origin {device:'zxcv305', name:'TomPhone', tags:['manage'], bundle}   # -> callsync POST [list]/origin

identity:tom [list]
  POST [list]/origin {device:'zxcv305', bundle}              # Tom's id is this list's; publishes the entry to the list's stream

personal:tom [channel]
  POST [channel]/origin {kind:'personal', name:'tom', manage:[identity:tom]}
  POST [channel]/accept {code:'foocorp-code'}               # asks the device that made the invitation; answers {request, expires}

# on Alice's device that invited him, once Tom asks and his list names the device he asked from
company:foo-corp [channel]
  POST [channel]/welcome {code, invitation}                 # spends the invitation; records Tom at 'write'; answers Tom with FooCorp's channel, kind and name

# on TomPhone, once answered
personal:tom [channel]
  POST [channel]/ref {channel:company:foo-corp, kind:'company', name:'FooCorp'}

# Alice's device then adds the devices Tom's list names to FooCorp's space, at 'write'
```

Not yet defined: how Tom joins Sales. Accepting writes a ref in the channel it runs on, which needs `manage` there, so Tom cannot accept from FooCorp's handle, which already points to Sales; accepting from his personal channel would put a ref to Sales there.

## Tom adds a second device

Needs peers; single-node, `POST [@carbon]/request` and `POST [identity]/welcome` fail with `501 SINGLE_NODE`.

```
# on TomTablet, asking to join and showing a code
system
  POST [@carbon]/request                                     # generates the key pair and starts its node; answers {code:'tom-code', device:'qwer117', expires}

# on TomPhone, scanning it
identity:tom [identity]
  POST [identity]/welcome {code:'tom-code', name:'TomTablet', tags:[]}   # registers its key bundle; answers it with the identity; -> callsync POST [list]/authors

identity:tom [list]
  POST [list]/authors {device:'qwer117', bundle}              # publishes the entry

# on TomTablet, once answered
system
  POST [@carbon]/identity {slug:'tom', device:'qwer117', joining:'qwer117'}   # records the identity; its node becomes Tom's

# on TomTablet, once it has synced identity:tom
identity:tom [channel]
  GET [channel]/refs                                         # personal:tom

personal:tom [channel]
  GET [channel]/refs                                         # FooCorp

company:foo-corp [channel]
  GET [channel]/refs                                         # Sales, Marketing, Service

team:sales (local)
  GET [@carbon]/status                                       # what Tom may do there depends on his access
```

Tom's own devices add TomTablet to Tom's own and personal channels' spaces as his list names it. Adding it to FooCorp's and Sales's spaces needs a device of one of their managers online, which reads Tom's list. The other way round, TomPhone inviting with `POST [identity]/invite` and TomTablet accepting with `POST [@carbon]/accept`, takes the same steps from the welcome on.

## Notes

- A `[channel]` ref only points; it grants nothing. Reaching a channel needs both the refs to exist and access to the channel, and what is possible there depends on that access. Which teams to show someone is up to the services running in the channel.
- A ref to a new channel is written by `POST [@carbon]/channel` through `POST [channel]/ref` in the channel it was called on, before the new channel's origin.
- `[list]` publishes each device's public key and key bundle; `[identity]` keeps its name and tags, which only the person's own devices share. Its private key stays in `system`.
- `[identity]` in an identity's own channel is CarbonDB's own service for the identity's origin and what it notes of its devices. The `[identity]` FooCorp names is the app's own role service, registered on the device as `roles`. Names resolve per channel, so they never collide; a package name is still device-wide, so an app cannot register a package called `identity`.
- `manage` is CarbonDB's own permission, per channel. CarbonDB maps it onto p2panda's Manage, which p2panda grants only to individual devices.
- `manage:[identity:alice]` on Alice's own channel lists the identity itself; its id is known before its origin is written, since it is its list's, derived from the first device's key.
- `manage:[company:foo-corp]` stands for FooCorp's managers: a manage entry naming a channel is recorded in the child as the identities it expands to. Not built.
- `manage:[]` means no one may change the channel: add services or members, or delete it.
- `cascade` lives on the ref. `remove` means losing access to FooCorp removes access to Sales; `delete` means deleting FooCorp deletes Sales, given manage rights there. Without `delete`, Sales stays.
- `manage` and `cascade` are set when a channel is created; `POST [channel]/manage` adds managers. Moving a channel to a different parent is undefined ([backlog](backlog/reassign-space-parent.md)).
