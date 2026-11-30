// remove the TypeScript register wrapper's entry argument before process startup
process.argv.splice(2, 1);

// load only after argv matches the built renderer process contract
import("./process");
