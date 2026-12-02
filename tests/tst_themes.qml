import QtQuick
import QtTest
import "../shell/themes/ThemeProvider.js" as ThemeProvider

TestCase {
    name: "Themes"

    readonly property string shippedDir: "/usr/share/speshell/themes"
    readonly property string themesDir: "/home/me/.config/speshell/themes"
    readonly property var themesDirs: [shippedDir, themesDir]
    readonly property string scan: [
        "theme\t" + shippedDir + "/fire",
        "ini\t[Theme]",
        "ini\tname = Fire",
        "ini\tdescription = Embers and ash.",
        "ini\t[Colors]",
        "ini\taccent = #e5482e",
        "ini\tbase = #1d1416",
        "theme\t" + shippedDir + "/cosmos",
        "ini\t[Theme]",
        "ini\tname = Cosmos",
        "theme\t" + themesDir + "/broken",
        "ini\t[Theme]",
        "ini\teffects = smoke",
        "ini\t[Colors]",
        "ini\ttext = white",
        "ini\tglow = #ffffff",
        "theme\t" + themesDir + "/cosmos",
        "ini\t[Theme]",
        "ini\tname = My Cosmos",
        "theme\t" + themesDir + "/ember",
        "ini\t[Theme]",
        "ini\teffects = fire",
        "effects\t" + shippedDir + "/fire",
        "effects\t" + shippedDir + "/cosmos",
        "effects\t" + themesDir + "/fire",
        "wall\t" + shippedDir + "/fire/agni-kai.jpg",
        "wall\t" + shippedDir + "/cosmos/galaxy.jpg",
        "wall\t" + themesDir + "/fire/zuko/ember_island.png",
        "wall\t" + themesDir + "/cosmos/galaxy.jpg",
        "wall\t" + themesDir + "/nord/fjord.webp",
        "wall\t" + themesDir + "/loose.jpg",
        ""
    ].join("\n")

    function test_findsThemesAndWallpapers() {
        const parsed = ThemeProvider.parseScan(scan, themesDirs);
        compare(parsed.themes.map(t => t.id), ["broken", "ember", "fire", "cosmos", "nord"]);
        compare(parsed.wallpapers.map(w => w.theme), ["cosmos", "fire", "fire", "nord"]);
        const fire = ThemeProvider.findTheme(parsed.themes, "fire");
        compare(fire.name, "Fire");
        compare(fire.description, "Embers and ash.");
        compare(fire.colors.accent, "#e5482e");
    }

    function test_userFolderOverridesShipped() {
        const parsed = ThemeProvider.parseScan(scan, themesDirs);
        // The user's theme.ini replaces the shipped one, keys and all.
        const cosmos = ThemeProvider.findTheme(parsed.themes, "cosmos");
        compare(cosmos.name, "My Cosmos");
        // Its folder holds no effects, so the shipped ones stay.
        compare(cosmos.effects, "cosmos");
        compare(cosmos.effectsDir, shippedDir + "/cosmos");
        // A user folder holding effects replaces the shipped ones of the same name.
        compare(ThemeProvider.findTheme(parsed.themes, "fire").effectsDir, themesDir + "/fire");
        // Wallpapers from both folders add up; the user's copy replaces the shipped one.
        compare(parsed.wallpapers.filter(w => w.theme === "fire").length, 2);
        compare(parsed.wallpapers[0].path, themesDir + "/cosmos/galaxy.jpg");
    }

    function test_badThemeIniIsReportedNotApplied() {
        const broken = ThemeProvider.findTheme(ThemeProvider.parseScan(scan, themesDirs).themes, "broken");
        compare(broken.effectsDir, "");
        compare(broken.colors, ({}));
        verify(broken.errors[0].indexOf("theme 'smoke' has no effects") >= 0, broken.errors[0]);
    }

    function test_themeBorrowsAnothersEffects() {
        const parsed = ThemeProvider.parseScan(scan, themesDirs);
        const ember = ThemeProvider.findTheme(parsed.themes, "ember");
        compare(ember.effects, "fire");
        compare(ember.effectsDir, themesDir + "/fire");
        // A theme with neither effects of its own nor a key naming others has none.
        compare(ThemeProvider.findTheme(parsed.themes, "nord").effectsDir, "");
        compare(ThemeProvider.findTheme(parsed.themes, "nord").errors, []);
    }

    function test_effectsNoneTurnsThemOff() {
        const theme = ThemeProvider.parseTheme("cosmos", "[Theme]\neffects = none", { cosmos: shippedDir + "/cosmos" });
        compare(theme.effects, "");
        compare(theme.effectsDir, "");
        compare(theme.errors, []);
    }

    function test_effectsCannotLeaveTheirFolder() {
        const theme = ThemeProvider.parseTheme("x", "[Theme]\neffects = ../fire");
        compare(theme.effects, "x");
        verify(theme.errors[0].indexOf("effects must be") >= 0, theme.errors[0]);
    }

    function test_wallpaperBelongsToTheFolderItIsIn() {
        compare(ThemeProvider.themeFor(themesDir + "/fire/zuko/a.png", themesDirs), "fire");
        compare(ThemeProvider.themeFor(shippedDir + "/cosmos/galaxy.jpg", themesDirs), "cosmos");
        compare(ThemeProvider.themeFor(themesDir + "/loose.jpg", themesDirs), "");
        compare(ThemeProvider.themeFor("/elsewhere/fire/a.jpg", themesDirs), "");
        compare(ThemeProvider.themeFor(themesDir + "-old/fire/a.jpg", themesDirs), "");
    }

    function test_rememberedWallpaperFallsBack() {
        const parsed = ThemeProvider.parseScan(scan, themesDirs);
        const island = themesDir + "/fire/zuko/ember_island.png";
        compare(ThemeProvider.themeWallpaper(parsed.wallpapers, "fire", ({})), shippedDir + "/fire/agni-kai.jpg");
        compare(ThemeProvider.themeWallpaper(parsed.wallpapers, "fire", { "fire": island }), island);
        // A remembered wallpaper that is gone, or belongs to another theme, falls back.
        compare(ThemeProvider.themeWallpaper(parsed.wallpapers, "fire", { "fire": "/gone.jpg" }),
            shippedDir + "/fire/agni-kai.jpg");
        compare(ThemeProvider.themeWallpaper(parsed.wallpapers, "nord", { "nord": island }), themesDir + "/nord/fjord.webp");
        compare(ThemeProvider.themeWallpaper(parsed.wallpapers, "broken", undefined), "");
    }

    function test_fileUrlEscapesPaths() {
        compare(ThemeProvider.fileUrl("/a b/c#1.jpg"), "file:///a%20b/c%231.jpg");
        compare(ThemeProvider.fileUrl(""), "");
    }

    function test_appPaletteFollowsTheBackground() {
        const palette = ({});
        ThemeProvider.colorKeys.forEach(key => { palette[key] = "#808080"; });
        palette.base = "#1d1416";
        palette.crust = "#120c0d";
        palette.text = "#f3e3d3";
        palette.accent = "#e8b04a";
        const dark = ThemeProvider.appPalette(palette);
        compare(dark.mode, "dark");
        compare(dark.colors.primary.default.color, "#e8b04a");
        compare(dark.colors.on_primary.default.color, "#120c0d");
        compare(Object.keys(dark.base16).length, 16);

        palette.base = "#eff1f5";
        palette.crust = "#dce0e8";
        palette.text = "#4c4f69";
        palette.accent = "#1e66f5";
        const light = ThemeProvider.appPalette(palette);
        compare(light.mode, "light");
        compare(light.colors.on_primary.default.color, "#eff1f5");
    }
}
