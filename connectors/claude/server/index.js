#!/usr/bin/env node
"use strict";
// The entry point: always serves. Claude Desktop loads it from its own host script, so
// « require.main === module » would be false there.
require("./fleet.js").serve();
