# Spec: the airport example

Written 2026-11-28 for Vinay to decide on. **Status: not built.** One area (Baggage) was written by hand as a pilot, in a scratch folder, to test the plan. Nothing is in any repository.

It comes from his messages: "we need to model an airport example with 1000s of entities and object ane links actions guadrails etc.", "we can commit this example to repo but maybe when someone pulls we show a way where they can select the example they want to load", and today: "ok build the spec for airport ontology complex. … if you need to run tests etc do it first".

One idea: **a model of an invented airport that is as big as careful modelling makes it and no bigger, built through the product, and honest about what nobody checked.** The pilot says that size is about 1,100 entities, not 1,500.

**Base:** `main` at `635a960` (v0.2.0 plus the Ledger page).

**The frame.** This is work package 13 of [2026-11-28-readiness-build-spec.md](2026-11-28-readiness-build-spec.md) ("the readiness spec", not yet approved). It builds on that spec's decisions **as recommended there**: 1 (an object is a row), 2 (budget 2,000 entities), 6 (two levels of areas), 7 (field sets), 8 (one flat list of names), 9 (folder layout), 14 and 15 (import from sheets, review by group), 16 to 19 (examples from a separate repository, fetched on request), 20 (size and honesty) and 21 (airport last). If Vinay decides one of those differently, the part of this spec that leans on it changes; each part says which it leans on. It also builds on [history-branches-identity](2026-11-28-history-branches-identity.md) (import branches), [sub-kinds](2026-11-27-sub-kinds.md) (kinds) and [people-areas-graph](2026-11-27-people-areas-graph.md) (owners, areas).

**It asks to change one readiness decision:** decision 20's size, from "about 1,500 entities and 10,000 to 12,000 things" to "about 1,100 entities and 6,300 things" (decision 1 below). The readiness budgets stay at 2,000.

**Standing rules, unchanged:**
- The ontology never executes and never holds credentials.
- Ontology is not data. Rows stay in their sources.
- Agents and builders write; people review.
- Honest status: a number says where it came from, and "unknown" is allowed.

**Words used here.** A *thing* is anything with a name in a space (entity, link, guardrail, action, metric, function, source, word). An *object* is one real item, such as Gate A12: a row, never a YAML file. *The pilot* is the hand-written Baggage area in the scratch folder. *WP n* is work package n of the readiness spec.

**Airport words, once.** *Airside* is the part behind security and the fence: runways, aprons, stands. *Landside* is the public part. A *stand* is where an aircraft parks; a *contact stand* touches the terminal, a *remote stand* is reached by bus. *Turnaround* is everything done to an aircraft between arriving and leaving. A *ground handler* is the company that does it. *AODB*: airport operational database, the airport's record of every flight. *RMS*: resource management system, which plans stands, gates, belts and desks. *DCS*: departure control system, the airline's system for check-in and boarding. *CUPPS*: common-use equipment, the shared desks and kiosks any airline can log in to. *BHS*: baggage handling system, the conveyors and sorters. *BRS*: baggage reconciliation system, which decides whether a bag may be loaded. *A-CDM*: airport collaborative decision making, a shared set of timestamps per flight that the airport, airlines, handlers and air traffic control all update. *MCT*: minimum connection time. *CMMS*: maintenance management system. *NOTAM*: a published notice to pilots, for example of a closed taxiway.

---

## Before and after

**Today.** A person who wants to know whether Lorefile can hold a real business opens the shipped examples: 10 to 12 entities each. Nothing shows a hub with a hundred links, an area tree, a rule that crosses three departments, or a source the agent is not allowed to read.

**After.** `lorefile examples add airport` downloads about 0.7 MB. The Overview opens on 13 area tiles: Airfield, Flight operations, Baggage and ten more. An agent is asked "flight XD011 is 40 minutes late: which transfer bags are at risk and what am I allowed to do?" and answers from the ontology: it finds `TransferConnection`, reads guardrail BAG-060 (a connection under the minimum connection time is at risk), sees that `approve_tail_to_tail` is blocked for bags that need screening here (BAG-062) and needs the transfer coordinator's approval, and says which system holds the rows and that it cannot read them itself.

**The same question without the ontology:** the agent guesses that "transfer bag" is a column somewhere, does not know the customs rule, and proposes moving the bags straight to the aircraft.

---

## Decisions

All for Vinay. The recommendation is in bold.

| # | Question | Options | Recommendation |
|---|---|---|---|
| 1 | Size (changes readiness decision 20) | **A. About 1,100 entities and 6,300 things: what the pilot's level of care comes to across 13 areas.** B. 1,500 entities, as the readiness spec said. C. 2,000 or more | **A.** Baggage, written without padding, is 60 entities. Twelve more areas at that care is 1,000 to 1,200. Reaching 1,500 means inventing entities nobody would look for. If a later area honestly needs more, it gets more: the number is an outcome, not a target. |
| 2 | Which airport | **A. An invented one: "Northfield International", two terminals, two runways, about 60 stands, a mid-size hub.** B. A real airport from public data. C. No airport, only types | **A.** B makes claims about a real operator's rules that we cannot check. C leaves the objects (decision 6) with nowhere to live. |
| 3 | Whose view | **A. The airport operator's. Airlines', handlers' and agencies' systems appear as sources the airport cannot fully read.** B. An airline's. C. Everybody's | **A.** It is the one seat that touches every area, and "you may see that a customs hold exists but not why" is exactly the kind of fact an agent needs. |
| 4 | Areas | **A. 13 top areas, 73 sub-areas (Part 1). The area palette grows from 8 colours to 14 (added to WP 7).** B. Merge down to 8 top areas to fit today's 8 colours. C. 12 | **A.** These are an airport's real departments. B puts Security inside Passengers and Environment inside Safety, which no airport would recognise. |
| 5 | Borrowing from standards (Part 9) | **A. Our own words everywhere. Structure and names may follow AIXM and FIXM (BSD licence, notice kept). Codes for sample rows come from Wikidata and OurAirports (public domain). Industry acronyms appear only as glossary words. Nothing is copied from IATA, ICAO, ACI or EUROCONTROL documents.** B. Import a standard's classes as the base. C. Ignore the standards | **A.** B: the two models with a confirmed open licence cover airfield and flight data only, about a fifth of the airport. C throws away names the industry already agrees on. |
| 6 | Sample rows | **A. About 45 reference tables (the airport's objects, about 2,500 rows) plus one invented day (30 flights, 300 bags and what hangs off them). Under 400 KB of CSV.** B. No rows. C. A simulated month | **A.** Without rows, `instances`, `validate` against a real gate and the "object is a row" lesson have nothing to show. C is data, not ontology. |
| 7 | Codes in the sample rows | **A. Invented airport and airlines with placeholder codes (`XA`, `XB`); real aircraft type designators (A320, B738), taken from Wikidata.** B. Real airlines | **A.** An invented airline cannot be misdescribed. Each invented code is checked against Wikidata before shipping so it is not somebody's real one (not yet done). |
| 8 | Field sets | **A. Eight (Part 4): validity, audit, approval, money, position, codes, planned and actual times, system reference.** B. None in the first version | **A.** In the pilot's 60 entities, "who did it" is spelled ten different ways (`recorded_by`, `decided_by`, `authorised_by`, …). That is the drift field sets stop. |
| 9 | Guardrail ids | **A. A three-letter area prefix and a number: `BAG-014`, `AFD-031` (Part 4 has the table).** B. One sequence, `AP-00123` | **A.** A person reading "BAG-062 blocks this" knows which department to call. |
| 10 | Kinds on two axes | **A. Change warning W116 so it stays quiet when two kinds of one parent choose their rows by *different* fields (added to WP 7).** B. Record each pair as "different on purpose" in `trust.yaml`. C. Allow kinds on one field only | **A.** A bag is a transfer bag *and* out of gauge; a flight is an arrival *and* a cargo flight. Today that warns for every pair (3 warnings in the pilot, an estimated 150 to 250 in the full model). B is hundreds of lines a person must click through. |
| 11 | Grades at shipping | **A. As they honestly are. Imported things are "proposed". An area becomes "accepted" when a named person has read it. Only the reference-table bindings can be "checked", against their own CSV.** B. Mark everything accepted | **A.** The example then also teaches what grades are for. |
| 12 | Who reviews | **A. Vinay accepts each area with the checklist in Part 7. The README says plainly that no airport professional has reviewed it and invites corrections.** B. Find an airport practitioner before shipping | **A**, and do B afterwards if someone offers. B would block the example on a person we don't have. |
| 13 | Rules today's rule language cannot say (anything with "now", a count over rows, or two rows of the same entity) | **A. Write the nearest row-level rule, say the rest in the guardrail's description, and tag it `needs-rule-language`. List them for a later spec.** B. Leave such guardrails out. C. Extend the rule language first | **A.** About one rule in seven that the pilot wanted could not be said (Part 3). B hides real rules; C is a product change that should not wait on an example or be designed by one. |
| 14 | Security content | **A. Model security the way a public airport document does: processes, roles, what must be true before what. No detection settings, screening thresholds, patrol patterns or pass formats.** B. Model it in full | **A.** It is an open-source file. |
| 15 | Personal data | **A. No names, documents or contact details in any sample row. Passenger and staff rows are references (`PX-7001`). Personal fields are declared on the entity, tagged `personal`, and their sources are described as restricted.** B. Realistic fake people | **A.** |
| 16 | When drafting starts | **A. Now, in sheets, for the spine and two areas; import when WP 8 exists.** B. After WP 1 to 4, as the readiness spec's "stop along the way" says. C. After everything | **A.** Sheets are CSV: they need nothing from the product, and Part 7 shows review, not drafting, is the slow part. The risk is that WP 8 changes the columns; Part 7 keeps the sheets close to the readiness spec's. |
| 17 | When it ships | **A. After WP 1 to 12, in format 3 (sub-areas, field sets).** B. A flat format-2 version now, converted later | **A.** B works (the pilot validates on today's `main`), but at full size the Overview takes seven and a half minutes to arrive and `summary` is 96,000 tokens (Part 5). The first thing it would teach is that the page hangs. |
| 18 | The pilot | **A. Keep it as the seed of the Baggage area: turned into sheets and imported first.** B. Throw it away | **A.** |
| 19 | Brand names of airport systems | **A. Generic names only ("the airlines' bag tracing system").** B. Real product names | **A.** No trademarks to get wrong, and the model fits any vendor. |

---

## Part 1 · The airport

**Northfield International** (invented). Two terminals, T1 and T2. Two parallel runways. About 60 stands, 45 gates, 10 reclaim belts, 110 check-in positions. Four airlines in the sample day, three ground handlers. It is a coordinated airport (airlines need a slot to operate), it has a night restriction, and it gets snow. Each of those is there because it brings rules with it.

### The area tree

Leans on readiness decision 6 (two levels). Owners are roles, never people. The counts are planned, not measured. Baggage's are the pilot's (60 entities, 65 guardrails, 16 actions, 10 metrics, 52 words) with a little room for what review adds and for links to the real hubs. The rest are estimates at the pilot's density, adjusted by how rule-heavy the area is.

| # | Area (prefix) | Sub-areas | Entities | Links | Guardrails | Actions | Metrics | Words |
|---|---|---|---|---|---|---|---|---|
| 1 | Airfield (AFD) | Runways and taxiways · Aprons and stands · Lighting and navigation aids · Works, closures and inspections · Winter operations and wildlife | 95 | 210 | 120 | 24 | 14 | 85 |
| 2 | Flight operations (FLT) | Schedule and slots · Flights and movements · Milestones · Stand and gate allocation · Disruption · Weather and air traffic | 105 | 290 | 125 | 34 | 22 | 110 |
| 3 | Turnaround and ground handling (TRN) | Turnaround tasks · Ground equipment · Fuelling · De-icing · Catering, cleaning and cabin · Pushback and towing · Load control | 110 | 280 | 150 | 36 | 18 | 105 |
| 4 | Passengers (PAX) | Check-in and documents · Security and border · Boarding · Transfers · Assistance · Lounges and care | 95 | 220 | 100 | 26 | 18 | 85 |
| 5 | Baggage (BAG) | Bags and tags · Check-in and acceptance · Sortation and screening · Make-up and loading · Transfer · Arrival and reclaim · Mishandling | 65 | 140 | 70 | 17 | 11 | 55 |
| 6 | Cargo and mail (CGO) | Acceptance and documents · Warehouse · Build-up and containers · Dangerous and special cargo · Customs and border checks · Mail and trucks | 80 | 180 | 100 | 24 | 12 | 75 |
| 7 | Security (SEC) | Passenger screening · Staff and vehicle access · Passes and vetting · Perimeter and patrols · Incidents and threat | 75 | 160 | 95 | 20 | 10 | 60 |
| 8 | Safety and compliance (SAF) | Safety reports · Risk and audits · Emergency and fire service · Airside driving · Regulation and obligations | 85 | 180 | 105 | 22 | 12 | 65 |
| 9 | Terminal and landside (TER) | Terminal spaces and gates · Check-in halls and shared equipment · Displays and announcements · Car parks · Roads and public transport · Cleaning, facilities and lost property | 95 | 200 | 85 | 24 | 16 | 75 |
| 10 | Assets and maintenance (AST) | Asset register · Work orders · Inspections and statutory checks · Bridges, lifts and escalators · Utilities · Stores and contractors | 90 | 200 | 90 | 24 | 14 | 65 |
| 11 | Commercial and finance (COM) | Airport charges · Airline agreements · Retail and concessions · Property · Billing · Budgets and projects | 95 | 210 | 75 | 22 | 20 | 80 |
| 12 | People and rosters (PPL) | Staff and organisations · Competences and training · Rosters and shifts · Absence and fatigue | 60 | 130 | 55 | 14 | 9 | 45 |
| 13 | Environment (ENV) | Noise · Emissions and energy · Water and de-icing run-off · Waste | 50 | 100 | 40 | 10 | 14 | 40 |
| | **Total** | **73** | **1,100** | **2,500** | **1,210** | **297** | **190** | **945** |

### Totals

| What | Planned | How we know |
|---|---|---|
| Entities | about 1,100, of which about 165 are kinds of another | pilot: 60 Baggage entities, 10 of them kinds |
| Fields | about 7,000 written; about 6,100 once field sets carry the repeated ones | pilot: 390 on 67 entities, 6.8 per entity that is not a kind |
| Links | about 2,500 | pilot: 83 inside Baggage plus its stubs; cross-area links to the hubs add the rest (estimate) |
| Guardrails | about 1,210 | pilot: 65, a little over one per entity |
| Actions | about 300 | pilot: 16 |
| Metrics | about 190 | pilot: 10 |
| Functions | about 45 | pilot: 3 |
| Sources | about 45, 2 of them readable | pilot: 13 for one area; most are shared |
| Glossary words | about 945 | pilot: 52 |
| Top areas / sub-areas | 13 / 73 | Part 1 |
| Field sets | 8 | Part 4 |
| Owner roles | about 75 | pilot: 19 for one area, many shared with neighbours |
| **Things** (as the readiness spec counts them) | **about 6,300** | sum of the rows above except fields, areas, field sets and roles |
| Sample rows | about 2,500 reference rows in 45 tables, plus one invented day | Part 2 |
| Files | about 1,600 | generated shape: 1,551 |
| Size | about 2 MB of YAML, under 0.4 MB of CSV, about 0.7 MB zipped | pilot: 108 KB YAML, 9 KB CSV, 44 KB zipped for 67 entities; scaled |

**Why not more.** Three ways to reach "thousands of entities" were looked at and turned down. (1) One entity per object (Gate A12): against decision 1 of the readiness spec. (2) One entity per message type, report or screen: those are fields or rows of `BagMessage`, not entities. (3) Kinds for every enum value: the sub-kinds rule is that a kind earns its place when it has its own fields, links or rules. With all three refused, a mid-size airport is about a thousand entities. The "1000s" in the request is met by things (6,300) and by objects (2,500 rows), and the load tests for 2,000 and 5,000 stay with the generator (WP 1).

### The spine

Twelve entities almost every area links to. They are drafted first, because an area cannot be imported until what it points at exists.

| Entity | Lives in | Linked from (planned share of all entities) |
|---|---|---|
| `Flight` | Flight operations / Flights and movements | 12% |
| `Airline` | Commercial and finance / Airline agreements | 6% |
| `StaffMember` | People and rosters / Staff and organisations | 6% |
| `Stand` | Airfield / Aprons and stands | 5% |
| `Passenger` | Passengers / Check-in and documents | 5% |
| `Asset` | Assets and maintenance / Asset register | 5% |
| `Aircraft`, `AircraftType` | Flight operations / Flights and movements | 4% |
| `Terminal` | Terminal and landside / Terminal spaces and gates | 4% |
| `Bag` | Baggage / Bags and tags | 3% |
| `GroundHandler`, `Organisation` | Turnaround / Turnaround tasks; People / Staff and organisations | 3% |

`Flight` will have about 130 links in and 40 fields. It is the test of the hub work in WP 4 (a `describe` that fits) and WP 7 (a hub in the Graph grouped by area).

### Area by area

Each block: what the area is for, its owner, its main entities, the links that matter, example guardrails and actions, metrics, sources, and words. Guardrail and action examples in full are in Part 3. System names are explained in Part 2.

**1 · Airfield (AFD), 95 entities.** The ground aircraft move and park on. *Owner:* Airfield operations manager.
- *Main entities:* `Runway`, `RunwayDirection`, `Taxiway`, `TaxiwaySegment`, `HoldingPoint`, `Apron`, `Stand` (kinds `ContactStand`, `RemoteStand`, `CargoStand`), `StandRestriction`, `DeicingPad`, `AirfieldLight`, `LightingCircuit`, `NavigationAid`, `AirfieldClosure`, `PublishedNotice`, `AirfieldWorksPermit`, `SurfaceInspection`, `ForeignObjectFind`, `WildlifeSighting`, `BirdStrike`, `SnowClearancePlan`, `SurfaceConditionReport`, `ObstacleSurvey`.
- *Key links:* `Stand` near `Terminal`; `StandRestriction` between two `Stand`s (one in use limits its neighbour); `AirfieldClosure` closes a `TaxiwaySegment`, `Runway` or `Stand`; `AirfieldWorksPermit` needs an `AirfieldClosure`; `AirfieldLight` is an `Asset`.
- *Guardrails (120):* wingspan and length limits per stand; neighbour restrictions; no works without a published closure; inspection after a bird strike or debris report before a runway reopens; low-visibility procedures need the lighting serviceable.
- *Actions (24):* `close_taxiway`, `reopen_runway`, `issue_works_permit`, `declare_low_visibility`, `record_surface_condition`.
- *Metrics (14):* runway occupancy, closures by cause, inspection completion, wildlife strikes per 10,000 movements, snow clearance time.
- *Sources:* `airfield_map`, `lighting_control`, `surface_movement`, `notice_feed`, `cmms`.
- *Words:* apron and ramp both mean `Apron`; bay and gate are both said for `Stand` (and "gate" also means `Gate`: the glossary says which); FOD; RWY; TWY; LVP.

**2 · Flight operations (FLT), 105 entities.** Which flights exist, when, and where they park. *Owner:* Airport operations centre duty manager.
- *Main entities:* `SeasonSchedule`, `Slot`, `SlotSeries`, `Flight` (kinds `Arrival`, `Departure`; `PassengerFlight`, `CargoFlight`, `PositioningFlight`), `Rotation` (an arrival and the departure the same aircraft makes next), `Aircraft`, `AircraftType`, `Movement`, `FlightMilestone`, `MilestoneDefinition`, `StandAllocation`, `GateAllocation`, `AllocationRule`, `Delay`, `DelayCause`, `Diversion`, `Cancellation`, `RecoveryPlan`, `WeatherReport`, `WeatherForecast`, `FlowRestriction`, `DepartureSequence`.
- *Key links:* `Rotation` joins two `Flight`s; `StandAllocation` puts a `Flight` on a `Stand`; `FlightMilestone` belongs to a `Flight` and is defined by a `MilestoneDefinition`; `Delay` has a `DelayCause`.
- *A modelling choice worth copying:* the 16 shared timestamps of a flight are **rows** of `FlightMilestone` (flight, milestone, target, estimated, actual), not 48 columns on `Flight`.
- *Guardrails (125):* no operation without a slot; night movements need a dispensation; a stand change must fit the aircraft and its neighbours; a target time cannot be earlier than the one before it.
- *Actions (34):* `allocate_stand`, `change_stand`, `change_gate`, `update_target_off_block_time`, `cancel_flight`, `approve_night_movement`, `swap_slots`.
- *Metrics (22):* on-time performance (to 15 minutes), stand and gate changes inside 30 minutes, taxi-out time, slot adherence, and a **modelled** `predicted_off_block_delay` beside the counted ones.
- *Sources:* `aodb`, `rms`, `shared_milestones`, `slot_coordination`, `flight_message_feed`, `tower_feed`, `weather_feed`.
- *Words:* STD, ETD, ATD and their arrival twins; TOBT, TSAT (target times, as glossary words pointing at rows of `MilestoneDefinition`); tail and reg both mean `Aircraft`; leg; turn.

**3 · Turnaround and ground handling (TRN), 110 entities.** What is done to an aircraft on the ground, by whom, with what. *Owner:* Ground operations manager.
- *Main entities:* `Turnaround`, `TurnaroundTask`, `TaskTemplate`, `ServiceLevelAgreement`, `GroundHandler`, `HandlingLicence`, `GroundEquipment` (kinds `Tug`, `BeltLoader`, `PassengerSteps`, `GroundPowerUnit`, `FuelBowser`, `DeicingRig`), `EquipmentCheck`, `FuelOrder`, `FuelUplift`, `FuelHydrantPit`, `DeicingRequest`, `DeicingTreatment`, `DeicingFluid`, `CateringOrder`, `CabinCleaning`, `WaterService`, `ToiletService`, `Pushback`, `Tow`, `LoadPlan`, `LoadSheet`, `HoldPosition`.
- *Key links:* `Turnaround` serves a `Rotation` on a `Stand`; `TurnaroundTask` is done by a `GroundHandler` with `GroundEquipment`; `DeicingTreatment` uses a `DeicingFluid` on a `DeicingPad`; `Pushback` uses a `Tug`.
- *Guardrails (150):* the most rule-dense area: fuelling with passengers on board, the time a de-icing treatment protects for, tug rated for the aircraft, no pushback without clearance, equipment with a failed daily check stays parked, the load sheet is signed before doors close.
- *Actions (36):* `start_fuelling`, `request_deicing`, `release_from_deicing_pad`, `approve_pushback`, `assign_equipment`, `close_turnaround`.
- *Metrics (18):* turnaround time against plan, task punctuality by handler, equipment availability, fuel uplift, de-icing queue time.
- *Sources:* `handler_ops`, `equipment_tracking`, `fuel_system`, `deicing_system`, `load_control`, `aodb`.
- *Words:* GSE; GPU; bowser; HOT (hold-over time); block time; ramp agent and dispatcher both mean a role of `StaffMember`.

**4 · Passengers (PAX), 95 entities.** A person's way through the building. *Owner:* Head of passenger services.
- *Main entities:* `Passenger` (kinds `TransferPassenger`, `AssistedPassenger`), `Booking`, `CheckIn`, `BoardingPass`, `TravelDocumentCheck`, `SecurityPassage`, `BorderCrossing`, `BoardingSession`, `BoardingEvent`, `GateStaffing`, `PassengerConnection`, `AssistanceRequest`, `AssistanceJob`, `MobilityEquipment`, `LoungeVisit`, `DisruptionCare`, `QueueMeasurement`, `PassengerFeedback`.
- *Key links:* `Passenger` travels on a `Flight`; `AssistanceJob` fulfils an `AssistanceRequest` and is done by a `StaffMember`; `BoardingSession` is for a `Flight` at a `Gate`; `Bag` belongs to a `Passenger`.
- *Guardrails (100):* nobody boards without clearing security; a no-show passenger's bags come off (joins BAG-040); assistance asked for in advance is at the gate before boarding closes; boarding does not close while a connecting passenger the airline chose to wait for is in the building.
- *Actions (26):* `board_passenger`, `offload_passenger`, `close_boarding`, `dispatch_assistance`, `rebook_misconnected_passenger`.
- *Metrics (18):* security queue time (share under the target), assistance waiting time, boarding start punctuality, missed connections, and a **modelled** `forecast_passengers_per_hour`.
- *Sources:* `dcs`, `shared_desks`, `queue_sensors`, `border_system` (restricted), `assistance_system`.
- *Words:* pax; PRM (person with reduced mobility); no-show; gate no-show; misconnect; SSR (a special service request on a booking).

**5 · Baggage (BAG), 65 entities.** The pilot; Part 6 describes it. *Owner:* Baggage operations manager.
- *Main entities:* `Bag` (kinds `LocalBag`, `TransferBag`, `RushBag`, `OutOfGaugeBag`), `BagTag`, `BagEvent`, `BagMessage`, `BagAcceptance`, `DangerousGoodsDeclaration`, `BhsZone`, `Sorter`, `SortPlanRule`, `ScreeningMachine`, `ScreeningDecision`, `EarlyBagStore`, `MakeUpPosition`, `MakeUpAllocation`, `UnitLoadDevice`, `LoadAuthorisation`, `BagLoad`, `BagOffload`, `TransferConnection`, `MinimumConnectionTime`, `ReclaimBelt`, `ReclaimAllocation`, `CustomsBagHold`, `MishandledBagFile`, `OnHandBag`.
- *Key links:* `Bag` belongs to a `Passenger`, departs on and arrived on a `Flight`; `TransferConnection` connects a `TransferBag` between two `Flight`s; `MakeUpAllocation` gives a `Flight` a `MakeUpPosition`; `LoadAuthorisation` authorises a `Bag` on a `Flight`.
- *Guardrails (65 written):* Part 3, rows 13 to 16, and 61 more.
- *Actions (16 written):* `accept_bag`, `load_bag`, `offload_bag`, `approve_tail_to_tail`, `allocate_reclaim_belt`, `change_reclaim_belt`, `forward_rush_bag`, `dispose_unclaimed_bag`.
- *Metrics (10 written):* mishandled bags per 1,000 passengers, short-shipped bags, first and last bag minutes, tag read rate, transfer connect rate, and two **modelled** ones.
- *Sources:* `brs`, `bhs_control`, `hbs_screening` (restricted), `dcs`, `bag_tracing`, `bag_message_feed`, `customs_system` (restricted), `baggage_forecast`.
- *Words (52 written):* BHS, BRS, LPN, EBS, MCT, tail to tail, rush, OOG, carousel, lateral, can, "lost bag" (which means a delayed one until day 21).
- *A lesson:* the pilot had an eighth sub-area, "Performance and contracts", with 3 entities. Under about 5 entities a sub-area is not worth a tile; they are folded into their neighbours in the plan.

**6 · Cargo and mail (CGO), 80 entities.** Freight from truck dock to aircraft and back. *Owner:* Cargo operations manager.
- *Main entities:* `Shipment`, `AirWaybill`, `HouseWaybill`, `Consignor`, `Consignee`, `FreightForwarder`, `CargoAcceptance`, `WarehouseLocation`, `StorageRecord`, `CargoBuild`, `CargoManifest`, `DangerousGoodsCheck`, `TemperatureControlledShipment`, `LiveAnimalShipment`, `CustomsDeclaration`, `CustomsRelease`, `BorderInspection`, `MailConsignment`, `TruckSlot`, `TruckDock`.
- *Key links:* `Shipment` flies on a `Flight`; `CargoBuild` uses a `UnitLoadDevice` (shared with Baggage); `CustomsRelease` releases a `Shipment`.
- *Guardrails (100):* nothing leaves without a customs release; dangerous goods are accepted only by a certified checker with the checklist complete; cold-chain shipments have a maximum time outside storage; known and unknown cargo are screened differently.
- *Actions (24):* `accept_shipment`, `release_to_consignee`, `build_cargo_unit`, `book_truck_slot`.
- *Metrics (12):* tonnes handled, truck waiting time, shipments delivered as booked, dangerous goods rejections.
- *Sources:* `cargo_system`, `customs_system` (restricted), `handler_ops`.
- *Words:* AWB; HAWB; ULD; DG; forwarder; shed; RFS (a truck run that carries a flight number).

**7 · Security (SEC), 75 entities.** Who and what may pass into the protected parts of the airport. *Owner:* Head of security. Modelled as decision 14 says.
- *Main entities:* `ScreeningCheckpoint`, `ScreeningLane`, `LaneOpening`, `ScreeningTeam`, `AccessPoint`, `AccessZone`, `AirsidePass` (kinds `PermanentPass`, `VisitorPass`, `VehiclePass`), `PassApplication`, `BackgroundCheck`, `EscortRecord`, `PerimeterSection`, `Patrol`, `SecurityIncident`, `ProhibitedItemFind`, `ThreatLevel`.
- *Key links:* `AirsidePass` is held by a `StaffMember` and admits to `AccessZone`s; `LaneOpening` is staffed by a `ScreeningTeam`; `EscortRecord` joins a `VisitorPass` to a `PermanentPass`.
- *Guardrails (95):* a lane opens only with its minimum certified team; a visitor is always escorted; a pass is valid only with a current background check and training; a lost pass is cancelled before a new one is issued.
- *Actions (20):* `open_screening_lane`, `issue_pass`, `suspend_pass`, `grant_zone_access`, `record_security_incident`.
- *Metrics (10):* queue time, lane hours opened against plan, pass applications waiting, incidents by type.
- *Sources:* `checkpoint_system`, `access_control`, `pass_office`, `video_system` (declared, never readable).
- *Words:* ID centre; airside pass; tailgating; HBS (points at Baggage).

**8 · Safety and compliance (SAF), 85 entities.** What went wrong or nearly did, what could, and what the airport has promised its regulator. *Owner:* Head of safety and compliance.
- *Main entities:* `SafetyReport` (kinds `RunwayIncursion`, `GroundDamage`, `FuelSpill`, `PersonalInjury`), `Investigation`, `CorrectiveAction`, `Hazard`, `RiskAssessment`, `Audit`, `AuditFinding`, `AerodromeCertificate`, `Obligation`, `Exemption`, `EmergencyPlan`, `EmergencyExercise`, `FireCategory`, `FireAppliance`, `FireCrew`, `AirsideDrivingPermit`, `DrivingOffence`, `VehicleApronPermit`.
- *Key links:* `Obligation` is the hub here: guardrails across the airport name the obligation they come from; `CorrectiveAction` closes an `AuditFinding` or an `Investigation`; `FireCategory` limits which `AircraftType`s may operate.
- *Guardrails (105):* fire cover must match the largest aircraft operating; a serious report is told to the regulator within a set time; a driver has a permit for the area they drive in; a corrective action cannot be closed by the person it was assigned to.
- *Actions (22):* `file_safety_report`, `downgrade_fire_category`, `close_corrective_action`, `suspend_driving_permit`.
- *Metrics (12):* reports per 1,000 movements, overdue corrective actions, ground damage rate, exercise completion.
- *Sources:* `safety_system`, `fire_service_log`, `permit_office`.
- *Words:* SMS (safety management system); MOR (a report the law requires); RFFS (rescue and fire fighting service); ADP.

**9 · Terminal and landside (TER), 95 entities.** The buildings and the way to them. *Owner:* Terminal operations manager.
- *Main entities:* `Terminal`, `Pier`, `Gate` (kinds `ContactGate`, `BusGate`), `GateRoom`, `CheckInDesk`, `CheckInAllocation`, `SelfServiceKiosk`, `SharedWorkstation`, `InformationDisplay`, `Announcement`, `CarPark`, `ParkingBooking`, `ParkingSession`, `ForecourtZone`, `TaxiRank`, `BusService`, `RailService`, `CleaningRound`, `ToiletBlock`, `LostPropertyItem`, `TrolleyStation`.
- *Key links:* `Gate` serves `Stand`s (one gate, several stands for bus gates); `CheckInAllocation` gives an `Airline` desks for a `Flight`; `InformationDisplay` shows a `Flight`.
- *Guardrails (85):* a gate room's capacity against the aircraft's seats; a desk allocation needs a working bag drop belt; international and domestic passengers do not mix at a gate; a display never shows a gate before it is confirmed.
- *Actions (24):* `allocate_check_in_desks`, `change_gate` (shared with Flight operations), `close_car_park_level`, `publish_announcement`.
- *Metrics (16):* desk use, kiosk availability, car park occupancy, forecourt dwell time, cleanliness audit score.
- *Sources:* `rms`, `shared_desks`, `display_system`, `parking_system`, `building_management`.
- *Words:* FIDS (the flight screens); CUPPS; kerb; drop-off; short stay.

**10 · Assets and maintenance (AST), 90 entities.** Everything the airport owns that can break. *Owner:* Head of engineering.
- *Main entities:* `Asset` (kinds `BoardingBridge`, `Lift`, `Escalator`, `ConveyorSection`, `Vehicle`), `AssetClass`, `AssetLocation`, `WorkOrder` (kinds `PlannedWork`, `ReactiveWork`), `MaintenancePlan`, `Fault`, `StatutoryInspection`, `Certificate`, `Isolation`, `PermitToWork`, `Contractor`, `SparePart`, `StockLevel`, `PowerSupply`, `Generator`, `EnergyMeter`.
- *Key links:* `WorkOrder` is on an `Asset`; `Isolation` locks off an `Asset` for a `PermitToWork`; `BoardingBridge` serves a `Stand`; Baggage's `ConveyorSection` and Airfield's `AirfieldLight` are `Asset`s.
- *Guardrails (90):* an asset with an expired statutory inspection is not in service; no work without a permit and its isolations in place; a bridge out of service turns its stand into a steps-only stand; a contractor's insurance is current.
- *Actions (24):* `raise_work_order`, `return_asset_to_service`, `issue_permit_to_work`, `schedule_planned_outage`.
- *Metrics (14):* availability by asset class, mean time to repair, planned against reactive share, overdue inspections.
- *Sources:* `cmms`, `building_management`, `energy_metering`.
- *Words:* PBB and airbridge and jetty all mean `BoardingBridge`; PPM; LOTO (lock-out, tag-out) means `Isolation`.

**11 · Commercial and finance (COM), 95 entities.** How the airport earns and bills. *Owner:* Chief commercial officer; Finance director for Billing.
- *Main entities:* `Airline`, `Tariff`, `Charge` (kinds `LandingCharge`, `ParkingCharge`, `PassengerCharge`, `NoiseCharge`), `ChargeRule`, `AirlineAgreement`, `Incentive`, `Concession`, `RetailUnit`, `ConcessionSalesReturn`, `Lease`, `Property`, `Invoice`, `InvoiceLine`, `CreditNote`, `Payment`, `Dispute`, `Budget`, `CapitalProject`.
- *Key links:* `Charge` is raised for a `Movement` under a `ChargeRule` of a `Tariff`; `Invoice` bills an `Airline`; `Concession` occupies a `RetailUnit` in a `Terminal`.
- *Guardrails (75):* a tariff change needs its consultation period; a disputed movement is not invoiced until resolved; a charge is waived only above a named level of approval; a concession's sales return is due before its invoice.
- *Actions (22):* `publish_tariff`, `raise_invoice`, `issue_credit_note`, `waive_charge`, `approve_incentive`.
- *Metrics (20):* aeronautical revenue per passenger, retail spend per passenger, days sales outstanding, and the clearest case of **basis**: `passengers_billed` (transactional, from invoices) beside `passengers_forecast` (modelled).
- *Sources:* `billing`, `finance_ledger`, `concession_returns`, `property_system`.
- *Words:* aero and non-aero revenue; MTOW (the weight a landing charge is based on); MAG (a concession's minimum guaranteed rent).

**12 · People and rosters (PPL), 60 entities.** Who works here and what they may do. *Owner:* Head of people.
- *Main entities:* `StaffMember`, `Organisation`, `Team`, `Role`, `Competence`, `CompetenceRecord`, `TrainingCourse`, `TrainingRecord`, `Licence`, `Roster`, `Shift`, `ShiftAssignment`, `OnCallDuty`, `Absence`, `RestPeriod`, `OvertimeRecord`.
- *Key links:* `ShiftAssignment` puts a `StaffMember` on a `Shift`; `CompetenceRecord` says a `StaffMember` holds a `Competence` until a date; actions in other areas name the `Competence` they need.
- *Guardrails (55):* minimum rest between shifts; nobody is assigned a task whose competence has lapsed; safety-critical roles have a maximum shift length; a roster change inside 24 hours needs the person's agreement.
- *Actions (14):* `assign_shift`, `swap_shift`, `record_training`, `approve_overtime`.
- *Metrics (9):* roster fill, overtime hours, training in date, absence rate.
- *Sources:* `hr_system`, `rostering`, `training_records`. All restricted.
- *Words:* FTE; duty; stand-by.

**13 · Environment (ENV), 50 entities.** What the airport puts into the air, the water and the neighbours' evenings. *Owner:* Head of sustainability.
- *Main entities:* `NoiseMonitor`, `NoiseEvent`, `NoiseComplaint`, `NightQuota`, `NightDispensation`, `EngineGroundRun`, `AirQualityStation`, `AirQualityReading`, `EmissionsInventory`, `EnergyUse`, `CarbonReport`, `SurfaceWaterOutfall`, `WaterSample`, `DeicingRunoffTank`, `WasteStream`, `WasteTransfer`.
- *Key links:* `NoiseEvent` is matched to a `Movement`; `NightDispensation` covers a `Flight`; `DeicingRunoffTank` collects from a `DeicingPad`.
- *Guardrails (40):* night movements within the quota; engine runs only in the run-up bay and outside night hours; no de-icing on a pad whose run-off collection is not working; a water sample over its limit is reported the same day.
- *Actions (10):* `grant_night_dispensation`, `approve_engine_ground_run`, `record_water_sample`.
- *Metrics (14):* night movements against quota, noise events over the limit, carbon per passenger (a **modelled** number from an emissions method, never added to metered energy), recycling rate.
- *Sources:* `noise_monitoring`, `air_quality`, `energy_metering`, `environment_log`.
- *Words:* QC (a noise quota count); curfew; scope 1, 2 and 3; glycol.

---

## Part 2 · Ontology and data

Leans on readiness decision 1. The test for every noun: *if the airport built another one tomorrow, would somebody edit YAML?* If yes, it is modelled wrong.

**Before:** `types/gate_a12.yaml`, `types/gate_a13.yaml`, … and a stand's wingspan limit copied into 60 files.
**After:** one `Stand` entity whose rows are `data/reference/stands.csv`. Guardrail AFD-012 reads the limit from the row. A new stand is one line of CSV.

### What becomes rows

| Kind of row | Examples | Shipped | Where |
|---|---|---|---|
| The airport's objects (reference rows) | terminals 2, piers 4, runways 2, runway directions 4, taxiway segments 80, stands 60, gates 45, check-in desks 110, kiosks 40, reclaim belts 10, make-up positions 18, screening lanes 16, access points 60, car parks 5, baggage system zones 30, assets 400 (a sample of the register), ground equipment 150, de-icing pads 4, noise monitors 12 | about 2,500 rows in 45 tables | `data/reference/*.csv`, source `reference_files` |
| Reference lists | airlines 4, ground handlers 3, aircraft types 12, minimum connection times 12, milestone definitions 16, delay causes 20 (our own wording), tariffs 15, competences 40, obligations 30, service levels 20 | included above | same |
| One invented day | flights 30, rotations 15, passengers 120 (references only), bags 300, bag events 900, stand and gate allocations 30, turnaround tasks 200, milestones 480, a closed taxiway, a de-icing morning | about 2,100 rows in 15 tables | `data/sample/*.csv`, source `sample_day` |
| Everything else | movements, scans, invoices, rosters, work orders, readings | none | declared sources, not readable here |

Size: under 400 KB of CSV (the pilot's 23 tables are 9 KB). No row describes a real person, flight or airline.

The sample day is written so the worked examples in Part 3 can be run: a wide-body planned onto a stand that cannot take it, a transfer bag under the minimum connection time, a reclaim belt out of service, a late inbound flight.

### Sources

About 45. Two are readable (`reference_files`, `sample_day`, both CSV). The rest are **declared**: the ontology says what the system is and which entity lives in which table or tool, and the agent uses its own access. Names are generic (decision 19).

| Group | Sources (connection names) |
|---|---|
| Flights | `aodb` (airport operational database), `rms` (resource management), `shared_milestones` (the collaborative decision making platform), `slot_coordination`, `flight_message_feed`, `tower_feed`, `weather_feed`, `notice_feed` |
| Airfield | `airfield_map`, `lighting_control`, `surface_movement` |
| Ground | `handler_ops`, `equipment_tracking`, `fuel_system`, `deicing_system`, `load_control` |
| Passengers and terminal | `dcs` (departure control), `shared_desks` (common-use equipment), `display_system`, `queue_sensors`, `assistance_system`, `parking_system`, `building_management` |
| Baggage | `brs`, `bhs_control`, `hbs_screening`, `bag_tracing`, `bag_message_feed`, `baggage_forecast` |
| Cargo | `cargo_system` |
| Security and safety | `checkpoint_system`, `access_control`, `pass_office`, `safety_system`, `fire_service_log`, `permit_office` |
| Maintenance and environment | `cmms`, `energy_metering`, `noise_monitoring`, `air_quality`, `environment_log` |
| Money and people | `billing`, `finance_ledger`, `concession_returns`, `property_system`, `hr_system`, `rostering`, `training_records` |
| Agencies (restricted) | `customs_system`, `border_system`, `video_system` |

Each source's description says who may read it. Three kinds of "you can't" are modelled on purpose, because agents meet all three: **restricted** (`hbs_screening`: decisions yes, images never), **somebody else's** (`customs_system`: the airport learns that a hold exists and nothing else), and **per-tenant** (`dcs`: one airline's passengers are invisible to another).

### One binding per entity (a gap)

Today an entity has one `source`. So `Bag` either points at the sample CSV (and `instances` works) or at `brs` (and the agent learns where the truth is), not both. The shipped ecommerce example has the same problem and solves it in a description. The pilot did the same: `Bag` is bound to `sample_day`, and the `sample_day` source says "never the history: that is brs and aodb".

**Addition to WP 7 (format 3):** an optional `sample:` beside `source:` on an entity. `where_is` answers with the real system; `instances` and `validate` read the sample and say so ("from the sample rows, not from brs"). The airport can ship without it, using the description workaround, for the 15 sample-day entities.

---

## Part 3 · Guardrails and actions: the showcase

A guardrail earns its place when a capable agent with no airport knowledge would get it wrong. Twenty-three worked examples follow. Each has the rule as it would be written, the reason in the words the guardrail's `rationale` would use, the owner, and the action it stands in front of. Numbers (15 minutes, 2.5 kg) are this invented airport's; the README says so.

Rows marked **pilot** exist in the pilot and were run against sample rows. The others are designs.

| # | Guardrail | Rule | Why | Owner | Guards |
|---|---|---|---|---|---|
| 1 | AFD-012 The aircraft fits the stand | `aircraft.wingspan_m <= stand.max_wingspan_m && aircraft.length_m <= stand.max_length_m` · block | Stand markings give a fixed clearance to the next stand and the taxi lane behind. A wider aircraft has no clearance, and wingtip strikes are the commonest serious apron accident. | Airfield operations manager | `allocate_stand`, `change_stand` |
| 2 | AFD-014 The neighbour allows it | `restriction.neighbour_occupied == true implies aircraft.wingspan_m <= restriction.reduced_wingspan_m` · block | Some stands share space: a wide-body on the centre line closes or narrows the stands either side. | Airfield operations manager | `allocate_stand`, `change_stand` |
| 3 | AFD-030 No works without a published closure | `permit.area_type in ["runway", "taxiway"] implies closure.notice_published == true` · block | Pilots learn that a taxiway is shut from the published notice. Men and machines on a taxiway that the charts say is open is how aircraft meet excavators. | Airfield operations manager | `issue_works_permit` |
| 4 | AFD-041 A runway reopens only after a clear inspection | `inspection.result == "clear" && inspection.after_event == true` · block | After a bird strike or a debris report there may be remains or metal on the surface. The next aircraft's engine finds it. | Airfield duty manager | `reopen_runway` |
| 5 | FLT-007 No slot, no flight | `flight.flight_type in ["passenger", "cargo"] implies flight.slot_id != ""` · block | At a coordinated airport the runway and terminal capacity is rationed by slot. An unslotted flight takes someone else's capacity and the airline can be fined. | Slot and schedule manager | `add_flight` |
| 6 | FLT-018 Night movements need a dispensation | `movement.in_night_period == true implies movement.dispensation_id != ""` · block | The night quota is a planning condition. Every movement over it is reported to the authority and can cost the airport its operating hours. | Head of sustainability | `approve_night_movement` |
| 7 | FLT-031 No gate change once boarding has started | `session.status == "not_started"` · block; and FLT-032 `flight.minutes_to_departure >= 40` · warn | Passengers are at the gate or walking to it. A change now loses some of them, strands assisted passengers, and the bags of those who miss it must come off. | Terminal duty manager | `change_gate` |
| 8 | TRN-020 Fuelling with passengers on board | `fuelling.passengers_on_board == true implies fuelling.cabin_crew_at_doors == true && fuelling.fire_service_informed == true` · block | A fuel fire with people on board needs the exits manned and usable, and the fire crews already knowing. | Fuel safety lead | `start_fuelling` |
| 9 | TRN-044 De-icing protects for a limited time | `departure.minutes_since_treatment_start <= treatment.holdover_minutes` · block | Anti-icing fluid keeps frost and snow off for a time that depends on the fluid and the weather (the hold-over time). Past it, the wing must be treated again. The captain has the final say; this rule stops an agent sequencing a departure as if it were still protected. | De-icing coordinator | `release_from_deicing_pad` |
| 10 | TRN-061 The tug is rated for the aircraft | `tug.max_tow_kg >= aircraft.max_takeoff_kg && aircraft.towbar_type in tug.towbar_types` · block | An under-rated tug cannot stop the aircraft; a wrong tow bar shears the nose gear. | Ground operations manager | `approve_pushback`, `assign_equipment` |
| 11 | PAX-033 Nobody boards uncleared | `passenger.security_status == "cleared" && (flight.border_status == "international" implies passenger.documents_checked == true)` · block | Security: an unscreened person airside. Border: the airline is fined and must fly the passenger back. | Head of security; Airline station manager | `board_passenger` |
| 12 | PAX-051 Assistance arrives before boarding closes | `request.pre_notified == true implies job.status in ["with_passenger", "complete"]` · warn | The law gives a passenger who asked in time the right to be helped onto the flight. Closing without them is a complaint to the regulator, not just a missed flight. | Passenger assistance manager | `close_boarding` |
| 13 | BAG-040 A bag flies only if its passenger does **(pilot)** | `authorisation.authority in ["authorised", "authorised_unaccompanied"]` · block | Passenger and bag are reconciled before departure: the bag of someone who did not board comes off. | Airline station manager | `load_bag` |
| 14 | BAG-060 A connection under the minimum time is at risk **(pilot)** | `estimated_connection_minutes >= minimum_connection_minutes` · warn | Not a block: the airline may have sold it, or a delay created it. But someone must choose now: a direct run, or tell the passenger. | Transfer baggage coordinator | (on `TransferConnection`; read before `approve_tail_to_tail`) |
| 15 | BAG-062 and BAG-063 Direct aircraft-to-aircraft transfer **(pilot)** | `connection.needs_rescreening == false` · block; `!(inbound.border_status == "international" && outbound.border_status == "domestic")` · block | The direct run skips the screening machines and customs. Allowed only when neither is needed. | Hold baggage screening manager; Customs liaison officer | `approve_tail_to_tail` |
| 16 | BAG-071 International bags go to the international hall **(pilot)** | `flight.border_status == hall.border_status` · block | Customs stands after the international hall only. | Customs liaison officer | `allocate_reclaim_belt` |
| 17 | CGO-027 Nothing leaves without a customs release | `shipment.customs_status == "released"` · block | Handing over uncleared goods makes the warehouse the importer, with the duty and the penalty. | Customs liaison officer | `release_to_consignee` |
| 18 | CGO-015 Dangerous goods are accepted by a certified checker | `check.result == "accepted" && checker.dangerous_goods_certificate == "valid"` · block | A mis-declared shipment is found at acceptance or not at all. | Dangerous goods coordinator | `accept_shipment` |
| 19 | SEC-009 A lane opens with its minimum team | `team.certified_screeners >= lane.minimum_screeners` · block | Each position at a lane is a separate certified job. A short team means one of them is not being done. | Security duty manager | `open_screening_lane` |
| 20 | SAF-006 Fire cover matches the largest aircraft | `aircraft.fire_category <= airport.fire_category_available` · block | The number of fire vehicles and the water they carry are sized to the aircraft. With an appliance out of service the category drops, and larger aircraft may not operate until it is back. | Fire service watch manager | `allocate_stand`, `downgrade_fire_category` |
| 21 | AST-033 Out-of-date inspection, out of service | `asset.inspection_status == "in_date"` · block; and AST-034 on `allocate_stand`: `stand.stand_type == "contact" implies bridge.status == "in_service"` · warn | Lifts, bridges and pressure systems have inspections set by law. A bridge out of service also changes the stand: steps and a walk, which some flights cannot use. | Head of engineering | `return_asset_to_service`, `allocate_stand` |
| 22 | PPL-021 Rest, and a competence in date | `assignment.rest_hours_before >= 11 && record.status == "valid"` · block | Tired or unqualified people on safety-critical tasks. Also the first thing an investigator asks for. | Head of people | `assign_shift` |
| 23 | ENV-014 No de-icing where run-off is not collected | `pad.runoff_collection == "active"` · block | De-icing fluid in a stream strips the oxygen from it. The discharge consent has a limit and the fine is per event. | Head of sustainability | `request_deicing` |

**What the examples show an agent.**
- One action, many departments. `allocate_stand` is checked by Airfield (1, 2), Safety (20) and Maintenance (21). No single team could tell an agent all of it.
- A warn is not a weak block. BAG-060 and PAX-051 are warnings because a person is entitled to go ahead; the rationale says who.
- Approval is a name. Every action says who approves ("Transfer baggage coordinator"; "the agency that placed the hold, in its own system: nobody at the airport can approve this").
- Some actions are listed so the agent knows it cannot do them (`release_customs_hold`).

**From the pilot, for real.** One guardrail and its action as written:

```yaml
- id: BAG-062
  name: Tail-to-tail only for bags that need no screening here
  applies_to: approve_tail_to_tail
  rule: connection.needs_rescreening == false
  severity: block
  rationale: A tail-to-tail run skips the screening machines. That is allowed only when the origin airport's screening is recognised here; otherwise an unscreened bag reaches a hold.
  owner: Hold baggage screening manager
  tags: [security, transfer]
```

```yaml
action: approve_tail_to_tail
description: Approve a direct run of short-connecting bags from the inbound aircraft to the outbound one, skipping the sorter.
inputs: { connection: TransferConnection, inbound: Flight, outbound: Flight }
requires_approval_from: Transfer baggage coordinator
side_effects: Commits one of four transfer tugs for about 25 minutes and tells both handlers.
tags: [transfer]
```

And a check run on today's `main` against the pilot's sample rows (flight XD010 is an international arrival; RB-05 is out of service; T1-DOM is a domestic hall):

```
$ lorefile check allocate_reclaim_belt flight=XD010-20270312-A belt=RB-05 hall=T1-DOM aircraft=A359
✗ allocate_reclaim_belt is blocked by BAG-071, BAG-072, BAG-079.
 FAIL  BAG-071  International bags go to the international hall
         why: Customs stands after the international hall only. International bags delivered
              to a domestic belt leave the building uncleared, which the airport answers for.
```

**What the rule language could not say (decision 13).** The pilot has 65 guardrails. About ten more rules were wanted and could not be written as a rule on one row:
- *now*: "an interline agreement is valid today", "a damaged-bag report within 7 days", "a screening machine inside its calibration period", "unclaimed for 90 days";
- *a count over rows*: "no open offload request for this flight before it is released", "exactly one active tag per bag";
- *another row of the same entity*: "two flights are not on one make-up position at overlapping times".
About half were left out. The other half were written against a field that somebody else must keep true (`days_held`, `status: calibration_due`, `position.status == "available"`), with the rest in words. (A count from memory of the drafting, not a measured one.) A guardrail's `sql:` field exists in the format and is stored, but `validate` does not run it today. Extending the rule language is in "Later".

---

## Part 4 · Design that crosses areas

### Field sets (decision 8; leans on readiness decision 7)

| Set | Fields | Used by (estimate) |
|---|---|---|
| `validity` | `valid_from`, `valid_to` | 110 entities: tariffs, permits, restrictions, agreements, minimum connection times |
| `audit` | `recorded_at`, `recorded_by`, `changed_at`, `changed_by` | 300: every event and decision |
| `approval` | `approved_by`, `approved_at`, `approval_reference` | 90: permits, dispensations, waivers |
| `money` | `amount`, `currency` | 60 |
| `position` | `latitude`, `longitude`, `elevation_m` | 45: anything on the airfield map |
| `codes` | `iata_code`, `icao_code` | 8: airline, airport, aircraft type |
| `planned_actual` | `scheduled_at`, `estimated_at`, `actual_at` | 40: flights, tasks, deliveries |
| `system_reference` | `source_system`, `source_id` | 150: anything that came from another system |

Pilot evidence: `valid_from`/`valid_to` on 3 of 60 entities; `amount`/`currency` on 3; ten spellings of "who did it".

**Addition to WP 7:** including a set with a prefix, `includes: [{ set: planned_actual, prefix: off_block }]`, giving `off_block_scheduled_at` and so on. An entity often has two such triples (a turnaround task has a start and an end). Without a prefix the set can be used once per entity, which covers about two thirds of the uses.

### Kinds (leans on the sub-kinds spec as built)

About 165 kinds, at most 3 levels. A kind is written only when it has its own field, link or guardrail. Examples: `Stand` → `ContactStand`, `RemoteStand`, `CargoStand`; `Flight` → `Arrival`, `Departure` and, on another field, `PassengerFlight`, `CargoFlight`, `PositioningFlight`; `GroundEquipment` → `Tug`, `BeltLoader`, …; `Asset` → `BoardingBridge`, `Lift`, `Escalator`; `SafetyReport` → `RunwayIncursion`, `GroundDamage`, …; `Charge` → `LandingCharge`, `PassengerCharge`, ….

From the pilot:

```yaml
type: TransferBag
description: >
  A bag that arrives on one flight and leaves on another without its passenger collecting it.
  Its risk is time: see TransferConnection and MinimumConnectionTime.
extends: Bag
where: { origin_type: transfer }
domain: "Baggage / Bags and tags"
owner: Baggage operations manager
```

`lorefile check` then reports, unprompted: "`bag` was checked as a LocalBag (a kind of Bag), because origin_type is local" and "as a OutOfGaugeBag …, because gauge is out_of_gauge". That is the two-axis case working, and also why W116 fires (decision 10).

### Names (leans on readiness decision 8)

- Entities: singular, in the words the department uses, no area prefix unless the bare word is taken. `Bag`, not `BaggageItem`; `Stand`, not `AircraftParkingPosition`.
- A word two areas use differently gets one entity each with a qualified name, and the bare word goes in the glossary pointing at the commoner one with a description naming the other. "Gate" is `Gate` (the door in the terminal); the airfield's "gate" is `Stand`. "Transfer" is `TransferBag`, `TransferPassenger` or `Tow`. "Hold" is `HoldPosition` (in the aircraft), `CustomsBagHold` or a de-icing wait.
- Clashes found in the pilot before they happened: `Load` (bag load, load sheet, load plan), `Claim` (reclaim, a money claim), `Allocation`. Each is prefixed: `BagLoad`, `BaggageClaim`, `ReclaimAllocation`.
- Fields: `snake_case`, units in the name when a number has one (`weight_kg`, `first_bag_minutes`), `_at` for a moment, `_on` for a date, `_id` or `_code` for a reference.
- Links: a verb phrase read from the "from" side: `Bag departs_on Flight`.
- Actions: verb first: `change_gate`.
- Guardrail ids: prefix table in Part 1 (decision 9).
- Acronyms never name an entity. They are glossary words: BHS, MCT, TOBT.

### Files (leans on readiness decision 9)

```
ontology.yaml                                   13 areas, 73 sub-areas, no types: lists
types/baggage/transfer/transfer_connection.yaml one entity per file
fields/validity.yaml                            8 field sets
constraints/baggage/transfer.yaml               at most 50 guardrails a file
actions/baggage/approve_tail_to_tail.yaml
logic/baggage-metrics.yaml  logic/baggage-functions.yaml
glossary/baggage.yaml
sources/systems.yaml  sources/files.yaml
data/reference/*.csv  data/sample/*.csv
README.md
```

Two differences from the readiness layout, both found by the pilot:
- **Metrics and functions cannot share a file today.** A file with both fails: "unknown field `functions`, expected `metrics`". So `logic/<area>.yaml` is two files, or the loader learns to read both (addition to WP 7; either is fine, pick one).
- **Sample and reference rows get a folder each**, so a source's `path` is one folder.

### Owners (leans on people-areas-graph)

An owner is a role: "Baggage planning lead". About 75 in all. In `people.yaml` each is an entry with `team: true`. Two notes:
- `people.yaml` is "written by Lorefile only", so the importer must create these entries (addition to WP 8), or a person adds 75 teams by hand on the People screen.
- Guardrails with two owners (PAX-033: security and the airline) name the one who can change the rule; the other is in the rationale. Today's `owner` is one string.

### Grades (decision 11)

- On import everything is **proposed**. The page and MCP say so before any number or action.
- An area becomes **accepted** when its reviewer accepts it (Part 7).
- **Checked** is used only where it is true: the 45 reference-table bindings, checked against their own CSV by the release script.
- Expected at shipping: about 2,400 graded things (guardrails, words, bindings, metrics), all accepted or proposed, 45 checked. If an area was not reviewed in time it ships proposed, and its tile says so.
- **Not measured:** `trust.yaml` with 2,400 lines, written area by area on branches. The readiness spec names this risk. Part 5 has a first number.

### Numbers with a different basis

About 190 metrics: about 165 **transactional** (counted from an operational system), about 25 **modelled** (forecasts and estimates: passenger flow, bag flow, predicted delay, carbon). None attributed or experimental: an airport has no equivalent, and inventing one would be padding.

The pairs are put side by side on purpose, with the caveat written on the modelled one:

```yaml
- metric: forecast_bags_per_hour
  description: Departing bags expected into the baggage system for each of the next 48 hours, from bookings, check-in history and the flight schedule.
  source: { connection: baggage_forecast, tool: forecast_bag_flow, params: { horizon_hours: 48 } }
  grain: hour
  basis: modelled
  owner: Baggage planning lead
  caveats: A model output. Good to about plus or minus 12% in a normal week and much worse on the first day of school holidays. Never add it to a counted number.
```

### Standard identities

Where an entity is the same thing as a class in an openly licensed vocabulary, it carries `iri:` (the field exists today): `Runway`, `Taxiway`, `Apron`, `AircraftStand` from AIXM; `Flight`, `Aircraft` from FIXM; `schema:Airport`, `schema:Flight`, `schema:Airline` from schema.org. An estimate of 40 to 60 entities. Each mapping is checked by a person against the published model before it is written; none has been yet.

---

## Part 5 · What was measured

**Where.** Apple M2 Max, 12 cores, 32 GB, macOS 26.3: the readiness spec's machine. Release build of `main` at `635a960` (`lorefile 0.2.0`, full build with DuckDB, 47.7 MB), built into a scratch folder. `--no-examples`, `--no-auth`, 127.0.0.1, ports 7401 to 7403. One run each, not averaged. Other sessions' servers were running on the machine at the time, so small numbers may be a little high. The method and scripts are the readiness spec's (`bench.py`), with `/api/plane` moved last and given a time limit.

**What.** Three spaces:
- **pilot**: the hand-written Baggage area. 67 entities (60 Baggage, 7 stubs for other areas), 390 fields, 83 links, 65 guardrails, 16 actions, 10 metrics, 3 functions, 13 sources, 52 words, 23 CSV tables with 151 rows. 119 files.
- **ap1100**: generated, the shape of Part 1. 1,100 entities in 13 areas and 73 sub-areas (written as 73 flat areas named "Baggage / Transfer", which today's format accepts), 6,507 fields, 2,158 links with the ten hubs of Part 1, 1,228 guardrails, 300 actions, 160 metrics, 36 functions, 38 sources, 994 words, 155 kinds. 1,551 files, 2.0 MB of YAML, 282 KB zipped.
- **ap1500**: the same generator at the readiness spec's 1,500. 1,503 entities, 3,015 links, 1,681 guardrails, 2,076 files, 2.7 MB, 374 KB zipped.

| What | pilot (67 entities) | ap1100 | ap1500 | Readiness budget (at 2,000) |
|---|---|---|---|---|
| `lorefile validate` | 0.05 s | 2.9 s | 4.9 s | 1.5 s |
| Server start until it listens | 0.04 s | 0.08 s | 0.04 s | — |
| First request, `GET /api/spaces` (the picker) | 0.02 s | 2.8 s | 6.1 s | 2 s, once |
| `GET /api/summary`, first (loads the space again) | 0.22 s · 136 KB | 4.6 s · 2.6 MB | 6.7 s · 3.6 MB | — |
| `GET /api/summary`, warm (what the page loads first) | 0.08 s · 136 KB | 0.83 s · 2.6 MB | 0.88 s · 3.6 MB | 0.2 s · 300 KB |
| `GET /api/summary.md` | 0.01 s · 29 KB | 2.8 s · 384 KB | 4.8 s · 520 KB | — |
| `GET /api/plane` (the Overview and Graph) | 0.10 s · 54 KB | **452 s (7.5 minutes)** · 998 KB (97 KB gzipped) | **did not finish in 300 s**; stopped | 0.5 s |
| `GET /api/plane`, nothing changed | 2 ms | 26 ms | not reached | — |
| `GET /api/search?q=gate` | 2 ms | 18 ms | 18 ms | — |
| `GET /api/describe` of the hub | 1 ms · 8 KB (`Bag`, 20 links) | 11 ms · 31 KB (`Flight`, 132 links) | 10 ms · 39 KB (`Flight`, 175 links) | — |
| `GET /api/neighbors` of the hub, depth 1 / 2 | 5 KB / 11 KB | 38 KB / 170 KB | 50 KB / 250 KB | — |
| Server memory after these | 51 MB | 70 MB | 100 MB | — |
| MCP, first call of a session (loads the space) | under 0.2 s | 3.6 s | not run | 2 s |
| MCP `summary` | 29 KB ≈ 7,400 tokens | **375 KB ≈ 96,000 tokens** (6.2 s) | 507 KB ≈ 130,000 tokens (10.8 s) | 24 KB |
| MCP `search` | 0.7 KB | 5 KB | 5 KB | 24 KB |
| MCP `describe` of the hub | 10 KB | 39 KB ≈ 9,900 tokens | 49 KB ≈ 12,500 tokens | 24 KB |
| MCP `describe`, a typical entity | 2.7 KB | 4.1 KB | 3.7 KB | 24 KB |
| MCP `neighbors` of the hub, depth 1 | 6 KB | 47 KB ≈ 12,100 tokens | 63 KB ≈ 16,000 tokens | 24 KB |
| MCP `neighbors` of the hub, depth 2 | 14 KB | 213 KB ≈ 54,600 tokens | 314 KB ≈ 80,400 tokens | 24 KB |
| MCP `constraints_for` the hub | 1.1 KB | 1.4 KB | 1.8 KB | 24 KB |
| MCP `validate` with a wrong action name | not run | 9.4 KB (it lists all 300 actions) | not run | the 8 nearest names |
| One small save (`propose_patch` with `--allow-edit`: add a word; describe an entity) | not run | 12.1 s; 12.5 s | not run | 3 s |
| Accept everything (`trust accept --all`, 3,327 definitions) | not run | 10.2 s; `trust.yaml` becomes 348 KB, 3,334 lines; `validate` afterwards still 2.9 s | not run | — |

Tokens are bytes ÷ 4, an estimate. The save and the accept were run on copies of ap1100.

**What the numbers say.**
1. **The Overview is the wall.** At the recommended size it takes seven and a half minutes to arrive, and the server answers nothing else while it works. At 1,500 it had not arrived after five minutes. The readiness spec's arithmetic (entities × guardrails × links) predicts 6.5 minutes for ap1100 and about 17 for ap1500, so the measurement agrees with its diagnosis. WP 2 is not optional.
2. **An agent cannot start.** `summary` is 96,000 tokens. With real descriptions it will be more: the pilot's is 7,400 tokens for 67 entities, which scales to about 120,000. After `summary`, the hub is the problem: `describe(Flight)` and `neighbors(Flight)` are each over the planned ceiling, and depth 2 is 54,600 tokens.
3. **Validation and saves are slow but usable for drafting.** 2.9 s to validate, 12 s for one small save. The smaller size helps a lot here: the readiness spec measured 14.2 s and 57 s at 2,000. An import of one area is one validation, so the build path of Part 7 works once imports exist.
4. **Everything else is already fine.** Search, `describe` of an ordinary entity, `constraints_for`, memory.
5. **One area is fine today.** Every number for the pilot is small. An area can be drafted, validated and looked at on today's `main`; only its `summary` (29 KB) is over the planned ceiling.
6. **`trust.yaml` gets big but not slow.** 3,300 grades in one 348 KB file cost nothing measurable in `validate`. What was **not** measured is the readiness spec's actual worry: two branches each accepting an area and both rewriting that one file.

**Not measured:** the page in a browser (the readiness spec measured the drawing and found it fine); MCP over HTTP; accepting a proposal from the page; the real example, since it does not exist. ap1100 has the shape but generated words. Per entity the two are close in bytes (pilot: 1.6 KB of YAML with everything that hangs off the entity; generated: 1.8 KB), so timings should carry over; answer sizes will differ where real descriptions are longer, as point 2 says. Also not measured: `/api/plane` at 1,500 to the end; Windows and Linux; a branch conflict in `trust.yaml`.

---

## Part 6 · The pilot, and what it taught

**What it is.** The Baggage area of Northfield International, written by hand in the house style of `examples/ecommerce`: every field described, every blocking guardrail with a reason, every action with an approver and its side effects, sources that say what an agent may not read, 52 glossary words, 23 small CSV tables. It was written as a compact authoring file (one block per entity) and turned into one YAML file per entity by a script, which is the sheets idea in miniature.

**Result on today's `main`:** `✓ valid · 67 types · 83 relationships · 65 rules · 16 actions · 13 sources · 0 errors · 3 warnings`. The three warnings are W116 (decision 10). `check`, `instances`, `describe`, `search` and `where` all gave sensible answers on it. It took four rounds of `validate` to get there; each round is in the list below.

**Where today's format fought back.** Ordered by how much it would hurt at 1,100 entities.

| # | What happened | Evidence | Fix | Where it goes |
|---|---|---|---|---|
| 1 | No areas inside areas | The pilot's eight Baggage sub-areas became eight top-level areas named "Baggage / Transfer" and so on: all eight colours used by one department. | Sub-areas | WP 7, as planned |
| 2 | One bad line hides a whole file, then everything that pointed at it | A colon in a plain-English `rationale` ("Same reason: …") made a 16-guardrail file invalid. A bad line in the sources file gave 1 real error and 35 follow-on errors ("uses unknown connection `brs`"). | `validate` groups what follows from a file that failed to parse: "35 more errors come from this file". The importer always quotes text. | **Add to WP 2** (grouped diagnostics) and WP 8 |
| 3 | Kinds on two fields warn | `OutOfGaugeBag` (by `gauge`) against `LocalBag`, `TransferBag`, `RushBag` (by `origin_type`): 3 × W116 "a row can be both". True, and intended. | Decision 10 | **Add to WP 7** |
| 4 | A link's guardrail named in an action's `checks` fails at check time, silently passes `validate` | `allocate_reclaim_belt` listed BAG-070 (a rule on the link `allocates_belt`). `validate`: fine. `check`: "could not evaluate: Undeclared reference to 'reclaim_belt'". The rule had to be written twice (BAG-070 and BAG-079). | A warning when an action checks a link rule but has no effect on that link. Later: let an action say which inputs stand for the link's ends. | **Add to WP 7** (new warning) |
| 5 | Rules cannot say "now", count rows, or compare two rows | 11 of 65 guardrails (Part 3). | Decision 13 | Later |
| 6 | Shared fields drift | Ten spellings of "who did it" across 60 entities, written by one author in one sitting. | Field sets | WP 7, as planned; prefix is an addition |
| 7 | One binding per entity | `Bag` points at sample rows, so the ontology does not say `brs` is the truth except in prose. | `sample:` beside `source:` | **Add to WP 7** (Part 2) |
| 8 | Metrics and functions cannot share a file | `logic/baggage.yaml`: "unknown field `functions`, expected `metrics`". The readiness layout shows one `logic/<area>.yaml`. | Two files, or teach the loader | **Add to WP 7** |
| 9 | A source reached through an MCP server needs `tool:`, a database needs `table:` | 12 × E012 after switching three sources to `kind: mcp`. Fair, but the readiness sheets have one `table` column. | The sheets get a `tool` column | **Add to WP 8** |
| 10 | One area's summary is already too big | `summary` of the 67-entity pilot is 30 KB, over the planned 24 KB ceiling. | `summary(area=…)` must go down to the sub-area. The readiness spec says it will ("it lists the sub-areas"); this is the proof it is needed. | WP 4, as planned |
| 11 | Stubs | Baggage cannot validate without `Flight`, `Passenger`, `Stand`. The pilot carries 7 cut-down copies. | Build the spine first (Part 7). Accept-by-area already says "Stands needs an entity that sits in Runways". | Part 7; WP 10 as planned |
| 12 | Owner roles | 19 roles for one area, as free text. Nothing lists them or catches "Baggage ops manager" against "Baggage operations manager" until they are in `people.yaml`. | The importer writes `people.yaml` teams | **Add to WP 8** |
| 13 | Eight colours | 13 top areas. | 14 colours | **Add to WP 7** (decision 4) |

**What worked without a fight.** `domain:` on the entity with no `types:` list in `ontology.yaml`. Glossary words in `glossary/baggage.yaml` rather than the one root file. Guardrails in a folder per area. `where` kinds reading the parent's rows. Rules across a link (`bag_acceptance.weight_kg <= bag_drop_unit.max_weight_kg`). CSV sources in sub-folders. So the readiness layout is mostly a convention over what already loads.

**Where the pilot lives.** It was written in a local scratch folder (not durable): `pilot/` was the space; `pilot-src/` held the authoring file (`entities.lf`), the guardrails, actions, metrics, sources and words as written, and `build_pilot.py`; `gen_airport.py` and `bench_airport.py` were the generator and the timing script, and `bench_*.json` the results. Under decision 18 the pilot was turned into the Baggage sheets of the airport drafts, which are kept outside this repository until the examples repository exists.

---

## Part 7 · How it is built

Leans on readiness decisions 13 to 15 (import branches, accept by group, sheets) and on WP 8, 9 and 10.

### The sheets

The readiness spec's six sheets, plus what the pilot showed is missing. **Additions to WP 8:**

| Sheet | Readiness columns | Added |
|---|---|---|
| entities | name, area, kind_of, description, owner, source, table, key | `where` (for kinds), `includes` (field sets), `tool` (for MCP sources), `iri` |
| fields | entity, field, type, description, values, unit, key | — |
| links | from, name, to, cardinality, description | — |
| guardrails | id, applies_to, name, rule, severity, rationale, owner | `tags` |
| actions | name, description, inputs, checks, approval | `side_effects`, `effects` |
| words | term, means, description | — |
| **metrics** (new) | | name, description, connection, table or tool, filter, measure, grain, basis, owner, caveats |
| **functions** (new) | | name, description, inputs, outputs, runs, owner, caveats |
| **sources** (new) | | connection, kind, description, server, path |
| **field_sets** (new) | | set, field, type, description, unit |

One folder of sheets per area: `sheets/baggage/entities.csv` and so on. They live in the examples repository beside the example, so the next person can see how it was made.

### The order

| Step | What | Why this order |
|---|---|---|
| 0 | The spine (Part 1): 12 hubs with their fields, the 8 field sets, the area tree, the 45 sources, the reference CSVs for stands, gates, terminals, airlines, aircraft types | Everything points at it |
| 1 | Baggage | The pilot exists; it tests the path end to end with known content |
| 2 | Flight operations | The biggest hub; most other areas' rules read a flight |
| 3 | Airfield | Stands and closures, which Flight operations' rules need |
| 4 | Turnaround and ground handling | The densest rules |
| 5 | Passengers | |
| 6 | Terminal and landside | |
| 7 | Security | |
| 8 | Cargo and mail | |
| 9 | Safety and compliance | Its `Obligation` is then linked from the guardrails already written |
| 10 | Assets and maintenance | |
| 11 | People and rosters | |
| 12 | Commercial and finance | |
| 13 | Environment | |
| 14 | A pass across areas: names (W122), hub links, the sample day, the worked examples of Part 3 run for real | |

### One area, start to finish

1. **Draft.** An agent writes the area's sheets from this spec's block for it, the naming rules, and the pilot as the model. It may read the openly licensed sources of Part 9 and nothing else.
2. **Import.** `lorefile import --from-sheets sheets/turnaround --into airport`. It lands as a branch, `imports/turnaround-1`. `main` is untouched.
3. **Machine checks.** The import must compile. Then, on the branch: no blocking guardrail without a rationale; no entity without a key or an owner; every guardrail's fields exist (W104); names close to existing ones (W122); every action has an approver.
4. **Review.** The review screen opens on the summary. The reviewer goes sub-area by sub-area with this checklist:
   - Would the department recognise each entity's name?
   - Is any entity really an object (a row), a field, or a kind?
   - Does each blocking guardrail's reason say what goes wrong, in a sentence a new starter would understand?
   - Is each owner the role that can change the rule?
   - Is anything here that a public document would not say (decision 14)?
   - Does any text read as if copied (Part 9)?
5. **Accept by sub-area.** What is accepted is graded "accepted" by that person. What is not goes back to the agent with the reviewer's notes, as a second import on the same branch.
6. **Log.** Every rough edge in the product goes into BACKLOG. That is half the point: this is the acceptance test of WP 1 to 11.

### Who and how long

All estimates, from one pilot.
- **Drafting:** the pilot (60 entities and everything on them, plus rows) took under an hour of agent work, including four rounds of fixes. An area averages 85 entities: one to two hours of agent work each, with the sheets doing what the pilot's script did. Drafting is not the cost.
- **Review:** an area is about 85 entities, 95 guardrails and 23 actions. At a minute per entity and per guardrail, and reading rather than skimming, 3 to 4 hours per area for one person. Thirteen areas: 40 to 50 hours of Vinay's time. That is the real cost of the example, and the reason for decision 12.
- **Elapsed:** one area a working day is realistic: about three weeks, then the cross-area pass and the release ritual (three independent reviews and a verdict).
- A way to halve the review: Vinay reviews the six areas of Part 3's examples in full (Airfield, Flight operations, Turnaround, Passengers, Baggage, Security) and the rest ship "proposed", said plainly on their tiles. That is honest and still a complete example. It is an option, not the recommendation.

---

## Part 8 · How it ships, and what a user sees

Leans on readiness Part 9 (decisions 16 to 19) and WP 11.

- **Where it lives.** `lorefile/examples`, folder `airport/`, with `sheets/` beside it. Nothing in the main repository but one line in `examples.lock`: id `airport`, title, one-line description, the counts, the size, lowest format 3, and the examples repository's commit.
- **The file.** `lorefile-example-airport-<version>.tar.gz` on the GitHub release, about 0.7 MB (estimate: the pilot is 44 KB zipped for 67 entities; the generated ap1100 is 282 KB but its text repeats and compresses better than real prose). Its SHA-256 is in the list compiled into the binary.
- **Pinned.** The example downloaded by 0.3.0 is the one the 0.3.0 release job validated. Its CI in the examples repository also runs: `lorefile validate` clean; every sample-day scenario of Part 3 gives the expected verdict from `lorefile check`; no CSV row matches a real airline code list (decision 7).
- **Licence.** Apache-2.0, like the main repository. `NOTICE` carries the AIXM and FIXM copyright lines if decision 5 is A and any structure was borrowed.

**What a user sees.**

```
$ lorefile examples add airport
Downloading lorefile-example-airport-0.3.0.tar.gz (0.7 MB) … checked … unpacked.
@airport · Northfield International (invented) · 1,100 entities in 13 areas · read-only
Open http://127.0.0.1:7070/#space=@airport
```

First screen, the Overview at "fit all" (WP 7's areas-first view):

```
┌ Northfield International · an invented airport · 1,100 entities · 1,210 guardrails ┐
│ Grades: 1,650 accepted · 750 proposed (unverified) · 45 checked                    │
│                                                                                    │
│  [Airfield 95]──────[Flight operations 105]──────[Turnaround 110]                  │
│        │                   │        │                    │                         │
│  [Assets 90]        [Passengers 95]─┴──[Baggage 65]   [Cargo 80]                   │
│  [Terminal 95]  [Security 75]  [Safety 85]  [Commercial 95]  [People 60]  [Env 50] │
│                                                                                    │
│  Start here:  "Can I move this flight to stand B22?"   Guardrails only · Baggage   │
└────────────────────────────────────────────────────────────────────────────────────┘
```

(The grade numbers in the drawing are an illustration of the six-areas option in Part 7, not a result.)

The README, shown on the space's first open, says in this order: this airport is invented; what an object is and where the rows are; five things to try (below); how it was made (sheets, imports, who accepted what); that no airport professional has reviewed it; where to send corrections.

First things to try, each a link: (1) Layers → Guardrails only → Baggage. (2) Graph of `Flight`: a hub grouped by area. (3) `lorefile check allocate_stand …` with the wide-body from the sample day. (4) "Not yet accepted" across the space. (5) `lorefile examples add airport --copy-to spaces/my-airport` to change it.

---

## Part 9 · Standards and licences

Checked on 2026-11-28 from each body's own pages where they could be read. "Confirmed" means the licence text was read on an official page. Anything else is "unverified", and the recommendation is then not to copy.

| Source | What it is | What we could borrow | Licence, and where it was read | Verdict |
|---|---|---|---|---|
| **AIXM 5.1** | EUROCONTROL and FAA's model for aeronautical information: runways, taxiways, aprons, stands, navigation aids | Structure and names for Airfield; `iri:` targets | 3-clause BSD, in the header of the schema files (`aixm.aero/schema/5.1/AIXM_Features.xsd`). **Confirmed** for the 5.1 schemas. 5.2 and the UML model: not checked | **Borrow freely**, keep the copyright notice, don't use their names to endorse |
| **FIXM** | The flight information exchange model | Structure and names for Flight and Aircraft; `iri:` targets | 3-clause BSD, in the core schema headers (`fixm.aero/releases/…/AeronauticalReference.xsd`). **Confirmed** | **Borrow freely**, same conditions |
| **Wikidata** | Open structured data | Real codes for the sample rows (aircraft types; checking that our invented codes are unused) | CC0, public domain (`wikidata.org/wiki/Wikidata:Licensing`). **Confirmed** | **Borrow freely** |
| **OurAirports** | Community tables of airports, runways, navigation aids | Column ideas for runway and airport reference tables; code checks | The Unlicense, public domain (the data repository's LICENSE file). **Confirmed** from the repository; the website itself could not be read (expired certificate) | **Borrow freely** |
| **schema.org** | Web vocabulary with `Airport`, `Flight`, `Airline` | `iri:` targets | CC BY-SA 3.0 for the schema text (`schema.org/docs/terms.html`). **Confirmed** | **Names only.** Pointing at a term is what it is for; don't paste its descriptions (share-alike) |
| **OpenStreetMap aeroway tags** | Map tags: `aeroway=runway`, `taxiway`, `apron`, `parking_position`, `gate` | Words for the glossary | Data: ODbL. Tag documentation: CC BY-SA 2.0 (`openstreetmap.org/copyright`, the wiki's content licence page). **Confirmed** | **Names only.** No wiki text, no map geometry in the sample rows (both share-alike) |
| **IATA AIDX** | The XML message for flight updates between airlines and airports | Nothing copied | IATA's data exchange specifications licence: free to build products with, but "shall not publish, sell, sublicense, redistribute" the specification. **Confirmed** (the page was cut short; the clause on changes was not seen) | **Can't use** as a source of copied names or structure. Our `flight_message_feed` source says such messages exist |
| **IATA codes and manuals** (airline and airport codes, delay codes, the baggage tracking resolution, the schedules manual) | The industry's code lists and procedures | Acronyms as glossary words; a handful of codes as facts, taken from Wikidata | iata.org terms of use: IATA's copyright, personal non-commercial use, no "wholesale reproduction", and a bar on use with generative AI tools. **Confirmed** for the site terms. The paid manuals' own terms: not read | **Names only, no lists, no text.** `DelayCause` ships with our own 20 causes, not IATA's numbered list |
| **ICAO** (location indicators, aircraft type designators, the aerodrome annex and airport manuals) | The UN body's codes and standards | Terms as glossary words; type designators from Wikidata | "All rights reserved"; nothing reproduced without written permission; site terms: personal, non-commercial (`icao.int` copyright and terms pages). **Confirmed** for the general terms. The designator database's own terms: page not found | **Names only.** Every definition is in our own words |
| **EUROCONTROL A-CDM manual** (the milestone names and the target-time acronyms) | The implementation manual for collaborative decision making | The acronyms (TOBT, TSAT …) as glossary words | Not read: the official page refused automated reading. Second-hand: copying with credit for non-commercial use, no modification. **Unverified** | **Names only**, our own definitions, our own milestone list |
| **ACRIS** (ACI's semantic model) | The airport trade body's business vocabulary | Nothing | No licence found. The public repository has a README only; ACI's site says "all rights reserved". **Unverified** | **Can't use.** Read for ideas at most |
| **NASA ATM ontology** | An OWL ontology of US air traffic management | Nothing for now | No licence stated on the government data catalogue record; the files' own pages were not found. **Unverified** | **Can't use** until a licence is found. The readiness spec's idea of importing part of it with `import --from-rdf` waits on that |
| **IWXXM** | The weather report schemas | Nothing | No licence file or header found in the schemas or their repository. **Unverified** | **Can't use.** `WeatherReport` is modelled from first principles |
| **FAA NASR** | The US 28-day aeronautical data set | Nothing needed | Pages refused automated reading. Presumed a US government work, but that was not read from the FAA. **Unverified** | **Don't copy** until read; not needed for an invented airport |
| **EUROCONTROL AIRM** | A reference model for air traffic information | Nothing | No licence page found. **Unverified** | **Don't copy** |

**In short.** Two models (AIXM, FIXM) can shape names and structure, and they cover Airfield and part of Flight operations. Two data sources (Wikidata, OurAirports) can supply and check codes. Everything else is either closed, share-alike, or unclear, and gives us vocabulary only: the words people say, written into our glossary with our own descriptions.

**A rule for the drafting agents:** they are given the AIXM and FIXM feature lists and this spec. They are not given IATA, ICAO, ACI or EUROCONTROL documents, and the review checklist asks "does any text read as if copied?".

**Not legal advice.** Whether a short list of industry terms or a numeric limit (32 kg, 2.5 kg of dry ice) is protected at all is a question for a lawyer if it matters; the plan above avoids needing the answer.

---

## Part 10 · What it depends on

Which Lorefile features the airport needs, where they come from, and whether a first version could ship without. "Add" means this spec adds it to that work package.

| Feature | WP | Needed for | Ship without it? |
|---|---|---|---|
| Linear validation; one load per save | 2 | Every import and every accept | No. Measured: 2.9 s to validate and 12 s per small save at this size; bearable for a person, not for an importing agent |
| The Overview's data without the cubic loop | 2 | Opening the example at all | **No.** Measured: 7.5 minutes, with the server frozen |
| Follow-on errors grouped (add) | 2 | Drafting: one bad line gave 36 errors | Yes, with pain |
| Nothing freezes the server | 3 | Reviewing while an import validates | No |
| `summary` as a map; the 24 KB ceiling; `list`; paged `describe` and `neighbors` | 4 | Every agent question in Part 11 | **No.** Measured: `summary` is 96,000 tokens |
| The page loads in pages | 5 | First open; the lists of 1,210 guardrails | No |
| Layers in full | 6 | "Guardrails only · Baggage · not yet accepted": the review, and the first thing to try | Yes: the first version's kinds-only Layers would do, less well |
| Sub-areas (format 3) | 7 | The area tree | Yes, as 73 flat areas with "/" in the name (ap1100 does this), but it is 73 tiles in 8 colours |
| Field sets (format 3), with a prefix (add) | 7 | Part 4 | Yes: fields written out, about 900 more lines, and the drift the pilot showed |
| 14 area colours (add) | 7 | 13 top areas | Yes: colours repeat |
| W116 quiet for kinds on different fields (add) | 7 | Two-axis kinds | Yes, with 150 to 250 warnings or as many "different on purpose" records |
| Warning: an action checks a link rule it cannot evaluate (add) | 7 | Cross-area actions such as `allocate_stand` | Yes, but mistakes are found only when someone runs `check` |
| `sample:` beside `source:` (add) | 7 | The 15 sample-day entities | Yes, with the description workaround |
| Metrics and functions in one logic file, or the layout says two (add) | 7 | The layout | Yes: two files |
| W122 (names that differ by case or plural); `--layout` | 7 | The cross-area pass | Yes |
| Areas-first Overview, bundled lines, hubs grouped in the Graph | 7 | `Flight` with about 130 links; the first screen | No for the first screen |
| `import --from-sheets`, with the added sheets and columns (add); `propose_bundle`; `add_action` | 8 | The whole build path | No: without it this is 40 proposals of a minute each per area |
| The importer writes `people.yaml` teams (add) | 8 | 75 owner roles | Yes: by hand on the People screen |
| History, import branches | 9 | "main is untouched until Accept" | No |
| Review at size: summary, accept by group | 10 | Part 7, step 4 and 5 | No |
| Examples on request | 11 | Part 8 | No: the alternative is 1,600 files in every clone |
| "Modelling a large space" in the README | 12 | The README of the example points at it | Yes |
| A rule language with "now" and counts | Later | About 1 rule in 7 said in full | Yes (decision 13) |

**So:** the airport can be *drafted* now and *imported* when WP 2, 8 and 9 exist. It can be *shipped* when WP 1 to 11 are in. The additions are small next to their packages: six to WP 7, three to WP 8, one to WP 2.

---

## Part 11 · What an agent can answer with it

Ten questions, the tools in order, and what stands in the way today. "WP 4" means: at this size today's `summary` is 96,000 tokens, so the path needs the map first. The other tools already answer in a few KB, except where noted.

| # | Question | Path | Needs |
|---|---|---|---|
| 1 | "Can I move XD011 to stand B22?" | `summary` → `search("stand change")` → `describe(change_stand)` → `constraints_for(change_stand)` → `instances(Stand)` and `instances(AircraftType)` for the two rows → `validate(change_stand, …)` → answer with AFD-012, AFD-014, SAF-006, AST-034 and the approver | WP 4 |
| 2 | "Which bags are at risk if XD010 lands 45 minutes late?" | `search("short connection")` → `describe(TransferConnection)` → `constraints_for` (BAG-060, BAG-061) → `where_is(TransferConnection)`: `brs`, not readable here → the agent queries `brs` with its own access, or says it cannot | WP 4. Works on the pilot today |
| 3 | "What has to be true before fuelling starts with passengers boarding?" | `search("fuelling")` → `constraints_for(start_fuelling)` → the rationale of TRN-020 → `describe` the owner's role | WP 4 |
| 4 | "Who owns the rule about gate changes, and why is it there?" | `search("gate change")` → `describe(FLT-031)` → owner, rationale, grade ("proposed: no person has reviewed this", if so) | WP 4 |
| 5 | "What does TOBT mean here and where is it stored?" | `search("TOBT")` → the glossary word → `describe(FlightMilestone)` → `where_is` → `shared_milestones` | WP 4 |
| 6 | "How many bags did we mishandle last month, and can I compare that with the forecast?" | `search("mishandled")` → `describe(mishandled_bags_per_1000_passengers)`: transactional, caveats → `describe(predicted_misconnects)`: modelled → the agent shows them side by side and does not add them | WP 4. Works on the pilot today |
| 7 | "Which guardrails in Security has nobody accepted?" | `list(kind="guardrail", area="Security", grade="proposed")` | WP 4 (`list` is new) |
| 8 | "What touches a Stand?" | `neighbors(Stand)`: today 47 KB, about 12,000 tokens, for the hub at this shape; after WP 4, the first ring and counts by area | WP 4 |
| 9 | "A boarding bridge on A12 has failed. What changes?" | `path(BoardingBridge, Flight)` → `constraints_for(allocate_stand)` (AST-034) → `neighbors(Stand, area="Passengers")` for assistance → the agent lists: stand becomes steps-only, assisted passengers need a lift vehicle, allocations to re-check | WP 4; WP 7 for the area filter |
| 10 | "We agreed bags over 32 kg need a team lift tag from now on. Save that." | `propose_patch(add_property …)` or `add_guardrail` → a proposal → the reviewer accepts it on a copy of the example (`--copy-to`); the shipped example is read-only | WP 2 (today one small save at this size takes 12 seconds) |

On the pilot alone (67 entities) questions 2 and 6 were tried with the CLI's `search`, `describe`, `check` and `where` on today's `main`, and gave the answers above. The others are designs.

---

## Checks for the build

- The example validates with 0 errors on the release binary. Every remaining warning is listed in its README with the reason.
- It loads inside the readiness budgets for 2,000 entities (`validate` ≤ 1.5 s, Overview ≤ 2 s, no MCP answer over 24 KB).
- No YAML file per object: `grep` for a stand, gate or belt code under `types/` finds nothing.
- Every blocking guardrail has a rationale and an owner; every action has an approver; every entity has a description, an owner and (unless it is a `where` kind) a key and a source.
- The 23 worked examples of Part 3 each have a sample-day scenario, and `lorefile check` gives the stated verdict for each.
- Every area was imported as a branch and accepted through the page by a named person, or its tile says "proposed".
- No sample row names a real person, airline or flight. Invented codes were checked against Wikidata.
- No sentence in a description, rationale or glossary entry matches a sentence in the IATA, ICAO, ACI or EUROCONTROL sources (spot check of 50 by a reviewer who has the sources).
- `NOTICE` has the AIXM and FIXM lines if anything was borrowed.
- The three-review ritual (engineer, security, ontology) passes before the tag. The security review reads the Security area against decision 14.
- A fresh machine: `lorefile examples add airport`, then questions 1 to 9 of Part 11 through Claude, under 15,000 tokens each.
- The rough edges found on the way are in BACKLOG, each with the step that found it.

## Later

- A rule language that can say "now", count rows and compare two rows; or running a guardrail's `sql:` against readable sources.
- Review by an airport professional, area by area, with their name on the grade.
- Two owners on one guardrail.
- A second, smaller airport (one terminal, no slots, no snow) as a `--copy-to` exercise showing what changes.
- A simulated month of rows as a separate download, for people testing `query`.
- The same treatment for a hospital and a bank (readiness "Later").
- Mapping more entities to AIXM and FIXM, and exporting the Airfield area as RDF that an AIXM tool can read.
