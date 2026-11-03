# RFC 0016: A connection's upkeep

**Status:** Accepted, 2026-11-03, built.

## Summary

A connection that worked on the day it was set up can stop working later, or be used too hard. This RFC adds three things that keep one working: a sign-in that stopped working is recorded, told of once and listed until a person signs in again; a project sets how many calls of a connection one run may make and how many a day, for any connection, an MCP server's too; and a sign-in may let the person choose a place they already have at the service, such as a Google Drive folder in Google's picker.

## A sign-in that stopped working

A service's sign-in lapses when its refresh token is revoked or runs out, when the app it signed in with is removed, or when the service refuses a token that had not run out. The broker answers such a call with words ending in "sign in again" (`upkeep::SIGN_IN_AGAIN`), now also when a signed-in service answers 401. The first such answer, from an agent's call or an application's, records the lapse in `sign_ins_lapsed` (schema version 26), with what was said, as `connection.sign_in_lapsed` by the system, and tells the project's people one notice of the severity `action`: "Google Drive needs you to sign in again". `GET /v1/connections` and `GET /v1/mcp-servers` give each connection's `sign_in_lapsed`, null while it works. A call that works, or a person signing in again, clears it and acknowledges the notice.

## Limits on a connection's calls

`GET` and `PUT /v1/connections/{name}/limits` read and set `per_run`, the calls of the connection one run may make, and `per_day`, the calls the project's runs and applications may make in a day, together. Until a person sets them, 50 a run and 500 a day hold. Setting them is a person's alone, as loosening them lets a looping run go further; each is from 1 to 100,000, a run's at most a day's; recorded as `connection.limits_set`. The gateway refuses an agent's call past either as the limits' rule, so the guardrails see it, without asking the service; an application's call past the day's is refused as a connector's own limits are. A limit reached is told once a run (`info`) or a day (`action`), keyed in `connection_limits_told`. A connector's manifest limits, per minute and per day, still apply beside these.

## Choosing a place as one signs in

A connector's manifest may say how its sign-in chooses a place, `[connector.pick]`: the setting it fills, the approval page's extra query, and the parameter the service sends the person back with. `POST /v1/connections/{name}/sign-in` with `pick: true` adds the query; the callback hands the broker every parameter it was sent, and the broker keeps the first value of the named one as the setting, in place of what `after_sign_in` would make. Google Drive's pick is Google's picker for desktop apps: `trigger_onepick`, `allow_folder_selection` and folders only, the chosen ids back in `picked_file_ids`. The token never leaves the broker and no page loads Google's script. With the scope `drive.file`, the app then reaches the folder chosen; whether it reaches every file already in it is Google's to say, and is checked with a real account.

## Not in this

Renewing a sign-in without a person; limits per agent or per tool; choosing more than one place.
