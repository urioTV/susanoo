# sentinel: RUNNER: end names
# useScriptNames switched off: the same sections run under "%03ld" /
# SCRIPT_SECTION_FMT ("Section%03ld" for RGSS1: the "{0000}" form is RGSS3's),
# with the index in the array. mkxp.json in the game folder is the file that
# sets it (read from the game's own directory, before the user's copy).
load File.expand_path("names.rb", __dir__)
CASE["mkxp"] = %({ "useScriptNames": false })
