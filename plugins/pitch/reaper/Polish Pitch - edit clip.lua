-- Polish Pitch - edit clip
-- Opens the selected clip in Polish Pitch without capturing it, the way a double-click opens Melodyne in other DAWs:
-- adds Polish Pitch to the clip's track, hands it the clip's WAV file and song position through a request file, and
-- opens its window, which loads the clip.
-- Install: Actions > Show action list > New action > Load ReaScript, pick this file. To open clips by double-click:
-- Preferences > Mouse modifiers > Media item, Double click > pick "Script: Polish Pitch - edit clip.lua".

local TITLE = "Polish Pitch"

-- Must match import::request_path() in the plugin (the `directories` crate's data folder for "polish").
local function data_folder()
  local os_name = reaper.GetOS()
  if os_name:match("^Win") then
    return (os.getenv("APPDATA") or "") .. "\\polish\\data", "\\"
  elseif os_name:match("^OSX") or os_name:match("^macOS") then
    return os.getenv("HOME") .. "/Library/Application Support/polish", "/"
  end
  local xdg = os.getenv("XDG_DATA_HOME")
  if xdg and xdg ~= "" then
    return xdg .. "/polish", "/"
  end
  return os.getenv("HOME") .. "/.local/share/polish", "/"
end

local function json_string(text)
  return '"' .. text:gsub('\\', '\\\\'):gsub('"', '\\"') .. '"'
end

local function fail(message)
  reaper.ShowMessageBox(message, TITLE, 0)
end

local function main()
  local item = reaper.GetSelectedMediaItem(0, 0)
  if not item then
    return fail("Select an audio clip first.")
  end
  local take = reaper.GetActiveTake(item)
  if not take or reaper.TakeIsMIDI(take) then
    return fail("The selected clip has no audio.")
  end
  local path = reaper.GetMediaSourceFileName(reaper.GetMediaItemTake_Source(take))
  if not path:lower():match("%.wav$") then
    return fail("Polish Pitch reads WAV files. Glue or render this clip to WAV first (Item > Glue items).")
  end
  if math.abs(reaper.GetMediaItemTakeInfo_Value(take, "D_PLAYRATE") - 1) > 1e-9 then
    return fail("This clip plays at another rate. Glue it first (Item > Glue items).")
  end

  local position = reaper.GetMediaItemInfo_Value(item, "D_POSITION")
  local length = reaper.GetMediaItemInfo_Value(item, "D_LENGTH")
  local offset = reaper.GetMediaItemTakeInfo_Value(take, "D_STARTOFFS")
  -- Quarter-note position and tempo at the clip's start, for QUANTIZE TIME.
  local beats = reaper.TimeMap2_timeToQN(0, position)
  local tempo = 60 / (reaper.TimeMap2_QNToTime(0, beats + 1) - position)

  local folder, separator = data_folder()
  reaper.RecursiveCreateDirectory(folder, 0)
  local file = io.open(folder .. separator .. "pitch-load.json", "w")
  if not file then
    return fail("Couldn't write to " .. folder)
  end
  file:write(string.format(
    '{"path": %s, "position": %.9f, "offset": %.9f, "length": %.9f, "tempo": %.9f, "beats": %.9f}',
    json_string(path), position, offset, length, tempo, beats))
  file:close()

  local track = reaper.GetMediaItem_Track(item)
  reaper.Undo_BeginBlock()
  local fx = reaper.TrackFX_AddByName(track, "CLAP:Polish Pitch", false, -1)
  if fx < 0 then
    fx = reaper.TrackFX_AddByName(track, "Polish Pitch", false, -1)
  end
  if fx < 0 then
    reaper.Undo_EndBlock("Polish Pitch: edit clip", -1)
    return fail("Polish Pitch isn't installed (no CLAP or VST3 found).")
  end
  local _, name = reaper.GetSetMediaItemTakeInfo_String(take, "P_NAME", "", false)
  reaper.TrackFX_SetNamedConfigParm(track, fx, "renamed_name", "Pitch: " .. name)
  reaper.TrackFX_Show(track, fx, 3)
  reaper.Undo_EndBlock("Polish Pitch: edit clip", -1)
end

main()
