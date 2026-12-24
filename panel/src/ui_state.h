// What the panel remembers of itself between starts (not a setting): which sub-tab of the Output, Gaze, Eyelids and
// Advanced tabs was open last, whether the gaze scale's pairs are linked (their locks), the up gains the last whole
// eye fits measured (the fit writes their mean, gaze_fit::meanUpGain), whether "Get test versions" is on, and the last
// gaze error check's numbers for the Eye fit tab's "Gaze source" cards.
// Kept in its own small file, $XDG_STATE_HOME/frameeyeosc/panel.json (~/.local/state/frameeyeosc/panel.json), next to
// the records, so config.json isn't rewritten for it: frameeyeosc never sees it, and "Reset all" leaves it alone.
#pragma once

#include "json.h"

#include <string>
#include <vector>

/** The Advanced tab's sub-tabs, in the order the segmented control shows them. */
enum class AdvPage { Version, Trouble, Tools, Files, Data };

/** The Eyelids tab's sub-tabs, in the order its segmented control shows them. */
enum class LidsPage { Look, Blinks, Fine, Brows };

/** The Gaze tab's sub-tabs, in the order its segmented control shows them. */
enum class GazePage { Motion, Reach, Glitch };

/** The Output tab's sub-tabs, in the order its segmented control shows them: the main destination, other apps. */
enum class OutputPage { Main, Apps };

namespace ui_state {

/**
 * Where the file is: $XDG_STATE_HOME/frameeyeosc/panel.json, or ~/.local/state/frameeyeosc/panel.json.
 * @return the path
 */
std::string defaultPath();

/**
 * @param page a sub-tab
 * @return its name in the file ("version", "trouble", "tools", "files", "data")
 */
const char* pageName(AdvPage page);

/**
 * @param name a sub-tab's name
 * @param page where to write it
 * @return true if known
 */
bool parsePage(const std::string& name, AdvPage& page);

/**
 * The sub-tab open last.
 * @param path the file
 * @return it, or Version (the first time, or when the file is missing or broken)
 */
AdvPage readPage(const std::string& path);

/**
 * Remember the sub-tab open now (the file's other members are kept; written through a temporary file and rename).
 * @param path the file (its folder is made if missing)
 * @param page the sub-tab
 * @param error why it failed
 * @return true if written
 */
bool writePage(const std::string& path, AdvPage page, std::string& error);

/**
 * @param page an Eyelids sub-tab
 * @return its name in the file ("look", "blinks", "fine")
 */
const char* lidsPageName(LidsPage page);

/**
 * @param name an Eyelids sub-tab's name
 * @param page where to write it
 * @return true if known
 */
bool parseLidsPage(const std::string& name, LidsPage& page);

/**
 * The Eyelids sub-tab open last.
 * @param path the file
 * @return it, or Look (the first time, or when the file is missing or broken)
 */
LidsPage readLidsPage(const std::string& path);

/**
 * Remember the Eyelids sub-tab open now (as writePage).
 * @param path the file (its folder is made if missing)
 * @param page the sub-tab
 * @param error why it failed
 * @return true if written
 */
bool writeLidsPage(const std::string& path, LidsPage page, std::string& error);

/**
 * @param page a Gaze sub-tab
 * @return its name in the file ("motion", "reach", "glitch")
 */
const char* gazePageName(GazePage page);

/**
 * @param name a Gaze sub-tab's name
 * @param page where to write it
 * @return true if known
 */
bool parseGazePage(const std::string& name, GazePage& page);

/**
 * The Gaze sub-tab open last.
 * @param path the file
 * @return it, or Motion (the first time, or when the file is missing or broken)
 */
GazePage readGazePage(const std::string& path);

/**
 * Remember the Gaze sub-tab open now (as writePage).
 * @param path the file (its folder is made if missing)
 * @param page the sub-tab
 * @param error why it failed
 * @return true if written
 */
bool writeGazePage(const std::string& path, GazePage page, std::string& error);

/**
 * @param page an Output sub-tab
 * @return its name in the file ("main", "apps")
 */
const char* outputPageName(OutputPage page);

/**
 * @param name an Output sub-tab's name
 * @param page where to write it
 * @return true if known
 */
bool parseOutputPage(const std::string& name, OutputPage& page);

/**
 * The Output sub-tab open last.
 * @param path the file
 * @return it, or Main (the first time, or when the file is missing or broken)
 */
OutputPage readOutputPage(const std::string& path);

/**
 * Remember the Output sub-tab open now (as writePage).
 * @param path the file (its folder is made if missing)
 * @param page the sub-tab
 * @param error why it failed
 * @return true if written
 */
bool writeOutputPage(const std::string& path, OutputPage page, std::string& error);

/**
 * Whether each pair of the gaze scale was left linked (its lock closed): [0] left / right, [1] up / down.
 * @param path the file
 * @param linked where to write them (true, linked, the first time or when the file is missing or broken)
 */
void readGazeScaleLinks(const std::string& path, bool linked[2]);

/**
 * Remember whether each pair of the gaze scale is linked (the file's other members are kept).
 * @param path the file (its folder is made if missing)
 * @param linked [0] left / right, [1] up / down
 * @param error why it failed
 * @return true if written
 */
bool writeGazeScaleLinks(const std::string& path, const bool linked[2], std::string& error);

/**
 * The up gains the last whole eye fits measured ("fit_up_gains"), oldest first.
 * @param path the file
 * @return them (empty the first time, or when the file is missing or broken; numbers outside 0.5..2 are left out)
 */
std::vector<double> readUpGains(const std::string& path);

/**
 * Remember the up gains of the last whole eye fits (the file's other members are kept).
 * @param path the file (its folder is made if missing)
 * @param gains oldest first (empty: forget them, after "Reset" on the Eye fit tab)
 * @param error why it failed
 * @return true if written
 */
bool writeUpGains(const std::string& path, const std::vector<double>& gains, std::string& error);

/**
 * Whether "Get test versions" is on ("update_beta"): update checks then use frame-updater's beta channel.
 * @param path the file
 * @return it (false, off, the first time or when the file is missing or broken)
 */
bool readUpdateBeta(const std::string& path);

/**
 * Remember "Get test versions" (the file's other members are kept).
 * @param path the file (its folder is made if missing)
 * @param on whether it is on
 * @param error why it failed
 * @return true if written
 */
bool writeUpdateBeta(const std::string& path, bool on, std::string& error);

/**
 * Whether changing the output asks about its recommended settings ("output_prompt"; the prompt's "Don't ask again"
 * turns it off, the "Having trouble" page switches it).
 * @param path the file
 * @return it (true, asking, the first time or when the file is missing, broken or not a boolean)
 */
bool readOutputPrompt(const std::string& path);

/**
 * Remember whether changing the output asks about its recommended settings (the file's other members are kept).
 * @param path the file (its folder is made if missing)
 * @param on whether it asks
 * @param error why it failed
 * @return true if written
 */
bool writeOutputPrompt(const std::string& path, bool on, std::string& error);

/**
 * @param path the file
 * @return true if it is there (whatever it holds)
 */
bool exists(const std::string& path);

/**
 * Whether Advanced › Debug tools shows the developer's gaze checks ("dev_tools", set by hand; EyePanel::setDevTools).
 * @param path the file
 * @return it (false, hidden, when missing, broken or not a boolean)
 */
bool readDevTools(const std::string& path);

/**
 * The ids of the "what's new" intros already shown ("intros_seen", intro.h).
 * @param path the file
 * @param known set to whether the file has the member (false the first time, or when the file is missing or broken,
 *              or the member isn't an array: the caller decides whether that is a fresh install)
 * @return them (strings only)
 */
std::vector<std::string> readIntrosSeen(const std::string& path, bool& known);

/**
 * Remember the intros shown (the file's other members are kept).
 * @param path the file (its folder is made if missing)
 * @param ids their ids
 * @param error why it failed
 * @return true if written
 */
bool writeIntrosSeen(const std::string& path, const std::vector<std::string>& ids, std::string& error);

/**
 * The last gaze error check's numbers for the Eye fit tab's "Gaze source" cards ("gaze_sources_measured":
 * gaze_measure::sourceErrorsJson's object).
 * @param path the file
 * @return the object (null the first time, or when the file is missing or broken; gaze_measure::sourceErrorsFromJson
 *         reads either as never measured)
 */
JsonValue readGazeSources(const std::string& path);

/**
 * Remember the last gaze error check's numbers (the file's other members are kept).
 * @param path the file (its folder is made if missing)
 * @param value gaze_measure::sourceErrorsJson's object
 * @param error why it failed
 * @return true if written
 */
bool writeGazeSources(const std::string& path, const JsonValue& value, std::string& error);

}  // namespace ui_state
