.pragma library

function hasOwn(value, key) {
    return Object.prototype.hasOwnProperty.call(value, key);
}

function addError(errors, path, line, message) {
    errors.push({ path: path, line: line, message: message });
}

function parseIni(text) {
    const sections = Object.create(null);
    const errors = [];
    let current = null;
    const lines = String(text || "").replace(/^\uFEFF/, "").split(/\r?\n/);

    for (let i = 0; i < lines.length; i++) {
        const sourceLine = lines[i];
        const line = sourceLine.trim();
        const lineNumber = i + 1;
        if (line === "" || line.charAt(0) === "#" || line.charAt(0) === ";")
            continue;

        if (line.charAt(0) === "[") {
            const sectionMatch = line.match(/^\[([^\]]+)\]$/);
            if (!sectionMatch) {
                addError(errors, "$", lineNumber, "Malformed section header.");
                current = null;
                continue;
            }
            const sectionName = sectionMatch[1].trim();
            if (sectionName === "") {
                addError(errors, "$", lineNumber, "Section names must not be empty.");
                current = null;
                continue;
            }
            // Saving edits a section where it first appears, so it appears once.
            if (hasOwn(sections, sectionName)) {
                addError(errors, "$", lineNumber, "[" + sectionName + "] is there already, on line " + sections[sectionName].line + ".");
                // Its keys go unread, the header's error standing for them.
                current = false;
                continue;
            }
            // `read` and `used` are what build() looked at: the section, and its keys.
            sections[sectionName] = { values: Object.create(null), keys: [], line: lineNumber, read: false, used: Object.create(null) };
            current = sections[sectionName];
            continue;
        }

        if (current === false)
            continue;
        if (!current) {
            addError(errors, "$", lineNumber, "Properties must appear inside a section.");
            continue;
        }

        const equalsIndex = sourceLine.indexOf("=");
        if (equalsIndex < 0) {
            addError(errors, "$", lineNumber, "Expected 'key = value'.");
            continue;
        }
        const key = sourceLine.substring(0, equalsIndex).trim();
        if (key === "") {
            addError(errors, "$", lineNumber, "Property names must not be empty.");
            continue;
        }
        if (hasOwn(current.values, key)) {
            addError(errors, "$", lineNumber, "'" + key + "' is set already, on line " + current.values[key].line + ".");
            continue;
        }
        current.keys.push(key);
        current.values[key] = { value: sourceLine.substring(equalsIndex + 1).trim(), line: lineNumber };
    }

    return { sections: sections, errors: errors };
}

function section(document, name) {
    if (!hasOwn(document.sections, name))
        return null;
    document.sections[name].read = true;
    return document.sections[name];
}

function entry(document, sectionName, keyName) {
    const valueSection = section(document, sectionName);
    if (!valueSection || !hasOwn(valueSection.values, keyName))
        return null;
    valueSection.used[keyName] = true;
    return valueSection.values[keyName];
}

// Every section and key build() didn't read, so a misspelled one doesn't pass unseen.
function unknownErrors(document, errors) {
    for (const name in document.sections) {
        const valueSection = document.sections[name];
        if (!valueSection.read) {
            addError(errors, "$[" + name + "]", valueSection.line, "Unknown section.");
            continue;
        }
        valueSection.keys.filter(key => !valueSection.used[key]).forEach(key =>
            addError(errors, pathFor(name, key), valueSection.values[key].line, "Unknown setting."));
    }
}

function pathFor(sectionName, keyName) {
    return "$[" + sectionName + "]." + keyName;
}

// A search URL: HTTPS, with exactly one {query} placeholder for what was typed.
function isQueryUrl(value) {
    return /^https:\/\//i.test(value) && value.split("{query}").length === 2;
}

// build()'s readers of a value's text: each returns the value, or throws what is wrong.
function boolean(text) {
    const value = text.toLowerCase();
    if (value !== "true" && value !== "false")
        throw "Expected true or false.";
    return value === "true";
}

function number(pattern, message, minimum, maximum) {
    return text => {
        if (!pattern.test(text))
            throw message;
        const value = Number(text);
        if (value < minimum || value > maximum)
            throw "Expected a value from " + minimum + " to " + maximum + ".";
        return value;
    };
}

function integer(minimum, maximum) {
    return number(/^-?\d+$/, "Expected a whole number.", minimum, maximum);
}

function real(minimum, maximum) {
    return number(/^-?(?:\d+(?:\.\d+)?|\.\d+)$/, "Expected a number.", minimum, maximum);
}

function oneOf(allowed) {
    return text => {
        if (allowed.indexOf(text) < 0)
            throw "Expected one of: " + allowed.join(", ") + ".";
        return text;
    };
}

function queryUrl(text) {
    if (!isQueryUrl(text))
        throw "URL templates must use HTTPS and contain exactly one {query} placeholder.";
    return text;
}

// Language codes, each matching `pattern`, however they're separated, joined by
// `separator`; none is the fallback.
function languages(pattern, separator) {
    return (text, fallback) => {
        const codes = text.split(/[\s,+]+/).filter(code => code !== "");
        const wrong = codes.find(code => !pattern.test(code));
        if (wrong !== undefined)
            throw "'" + wrong + "' is not a language code.";
        return codes.length > 0 ? codes.join(separator) : fallback;
    };
}

// The settings in `document`, by section as config.ini has them, with every value
// checked and every missing one at its default.
function build(document, errors) {
    // [sectionName] keyName as `read` takes its text, or the text itself without one;
    // `fallback` when it is missing or wrong.
    const value = (sectionName, keyName, fallback, read) => {
        const valueEntry = entry(document, sectionName, keyName);
        if (!valueEntry)
            return fallback;
        try {
            return read ? read(valueEntry.value, fallback) : valueEntry.value;
        } catch (message) {
            addError(errors, pathFor(sectionName, keyName), valueEntry.line, message);
            return fallback;
        }
    };
    // A section whose keys are the user's own, as a list's or a map's: its [key, value]
    // pairs in file order, but for those `problems` (key, value) finds fault with.
    const pairs = (sectionName, problems) => {
        const valueSection = section(document, sectionName);
        const result = [];
        for (const key of valueSection ? valueSection.keys : []) {
            const valueEntry = valueSection.values[key];
            const found = problems(key, valueEntry.value);
            valueSection.used[key] = true;
            found.forEach(message => addError(errors, pathFor(sectionName, key), valueEntry.line, message));
            if (found.length === 0)
                result.push([key, valueEntry.value]);
        }
        return result;
    };
    const notEmpty = message => (key, text) => text === "" ? [message] : [];
    const list = sectionName => pairs(sectionName, notEmpty("List entries must not be empty.")).map(pair => pair[1]);
    const map = (sectionName, problems = notEmpty("Value must not be empty.")) => {
        const result = Object.create(null);
        pairs(sectionName, problems).forEach(pair => result[pair[0]] = pair[1]);
        return result;
    };
    return {
        appearance: {
            drawWallpaper: value("Appearance", "drawWallpaper", false, boolean),
            textScale: value("Appearance", "textScale", 1.0, real(0.8, 1.5)),
            launcherTransitionSpeed: value("Appearance", "launcherTransitionSpeed", 1.0, real(0, 3)),
            controlEffectsSpeed: value("Appearance", "controlEffectsSpeed", 1.0, real(0, 3)),
            wallpaperTransitionSpeed: value("Appearance", "wallpaperTransitionSpeed", 1.0, real(0, 3)),
            shuffleAtLaunch: value("Appearance", "shuffleAtLaunch", "off", oneOf(["off", "wallpaper", "theme", "both"]))
        },
        bar: {
            position: value("Bar", "position", "top", oneOf(["top", "bottom"])),
            height: value("Bar", "height", 40, integer(24, 64)),
            width: value("Bar", "width", 100, integer(20, 100)),
            margin: value("Bar", "margin", 0, integer(0, 64)),
            gap: value("Bar", "gap", 0, integer(0, 64)),
            outline: value("Bar", "outline", "edges", oneOf(["edges", "full"]))
        },
        audio: {
            scrollStep: value("Audio", "scrollStep", 5, integer(1, 100)),
            quickSwitch: list("Audio.QuickSwitch"),
            inputQuickSwitch: list("Audio.InputQuickSwitch"),
            deviceNames: map("Audio.DeviceNames"),
            inputDeviceNames: map("Audio.InputDeviceNames")
        },
        launcher: {
            width: value("Launcher", "width", 540, integer(280, 1200)),
            visibleRows: value("Launcher", "visibleRows", 5, integer(1, 20)),
            searchUrl: value("Launcher", "searchUrl", "https://duckduckgo.com/?q={query}", queryUrl),
            bangs: map("Launcher.Bangs", (key, url) => [
                /^[a-z0-9][a-z0-9-]{0,31}$/.test(key) ? "" : "Bang names must use lowercase letters, digits, or hyphens.",
                isQueryUrl(url) ? "" : "Bang URLs must use HTTPS and contain exactly one {query} placeholder."
            ].filter(message => message !== ""))
        },
        clock: {
            // "" hides the clock panel's calendar button.
            calendarUrl: value("Clock", "calendarUrl", "")
        },
        weather: {
            enabled: value("Weather", "enabled", false, boolean),
            location: value("Weather", "location", "")
        },
        notifications: {
            // -1 shows every toast.
            maxVisible: value("Notifications", "maxVisible", 3, text => text === "-1" ? -1 : integer(1, 50)(text))
        },
        power: {
            mode: value("Power", "mode", "balanced", oneOf(["maximum", "balanced", "saver"])),
            saverOnBattery: value("Power", "saverOnBattery", true, boolean)
        },
        battery: {
            lowLevel: value("Battery", "lowLevel", 20, integer(5, 50)),
            criticalLevel: value("Battery", "criticalLevel", 10, integer(2, 30))
        },
        // Minutes idle; 0 never.
        idle: {
            dimAfter: value("Idle", "dimAfter", 2, real(0, 240)),
            lockAfter: value("Idle", "lockAfter", 5, real(0, 240)),
            screenOffAfter: value("Idle", "screenOffAfter", 6, real(0, 240)),
            sleepAfter: value("Idle", "sleepAfter", 15, real(0, 240))
        },
        backlight: {
            device: value("Backlight", "device", ""),
            // 0 leaves the brightness alone on battery.
            batteryPercent: value("Backlight", "batteryPercent", 0, integer(0, 100))
        },
        nightLight: {
            enabled: value("NightLight", "enabled", false, boolean),
            temperature: value("NightLight", "temperature", 4000, integer(1000, 6500))
        },
        tools: {
            ocrLanguages: value("Tools", "ocrLanguages", "eng", languages(/^[A-Za-z0-9_]+$/, "+")),
            dictationLanguages: value("Tools", "dictationLanguages", "", languages(/^[a-z]{2,3}$/, ",")),
            dictationVocabulary: value("Tools", "dictationVocabulary", ""),
            dictationModel: value("Tools", "dictationModel", ""),
            // Minutes the speech model stays loaded after a dictation; 0 unloads it at once.
            dictationIdleMinutes: value("Tools", "dictationIdleMinutes", 5, integer(0, 1440))
        }
    };
}

// Every setting at its default, for before config.ini loads.
function defaults() {
    return build(parseIni(""), []);
}

function parseAndValidate(iniText) {
    const source = String(iniText || "");
    if (source.trim() === "")
        return { ok: false, config: null, errors: [{ path: "$", line: 1, message: "The configuration file is empty." }] };

    const document = parseIni(source);
    const errors = document.errors.slice();
    const config = build(document, errors);
    unknownErrors(document, errors);
    return errors.length > 0
        ? { ok: false, config: null, errors: errors.sort((a, b) => a.line - b.line) }
        : { ok: true, config: config, errors: [] };
}

function setIniProperty(sourceText, sectionName, keyName, newValue) {
    const lines = String(sourceText || "").split(/\r?\n/);
    let sectionStart = -1;
    let sectionEnd = lines.length;
    for (let i = 0; i < lines.length; i++) {
        const header = lines[i].trim().match(/^\[([^\]]+)\]$/);
        if (!header)
            continue;
        if (sectionStart >= 0) {
            sectionEnd = i;
            break;
        }
        if (header[1].trim() === sectionName)
            sectionStart = i;
    }

    const value = String(newValue === undefined || newValue === null ? "" : newValue).replace(/[\r\n]+/g, " ").trim();
    const replacement = keyName + " =" + (value !== "" ? " " + value : "");
    if (sectionStart >= 0) {
        for (let entryIndex = sectionStart + 1; entryIndex < sectionEnd; entryIndex++) {
            const equalsIndex = lines[entryIndex].indexOf("=");
            if (equalsIndex >= 0 && lines[entryIndex].substring(0, equalsIndex).trim() === keyName) {
                lines[entryIndex] = replacement;
                return lines.join("\n");
            }
        }
        // After the section's last line, not after the blank lines that close it.
        let insertAt = sectionEnd;
        while (insertAt > sectionStart + 1 && lines[insertAt - 1].trim() === "")
            insertAt--;
        lines.splice(insertAt, 0, replacement);
        return lines.join("\n");
    }

    if (lines.length > 0 && lines[lines.length - 1].trim() !== "")
        lines.push("");
    lines.push("[" + sectionName + "]", replacement);
    return lines.join("\n");
}
