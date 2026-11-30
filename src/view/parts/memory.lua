-- What the page leaves with its program for when the terminal starts it again (it was updated, or the
-- pane moved to another computer): the page begins with nothing then, and the program's library gives
-- back the one value the page left (`lib/kept.lua`). The value is one package of what the person set up
-- and only the page holds: the tabs in the order of the strip (each with its name, address, title and
-- size), the tab in front, the number the next tab is named by, the addresses of the tabs closed lately
-- (what `Reopen Closed Tab` brings back) and the words written in the address field and not gone to.
-- What is open over the page (the palette, the shortcuts, a question) and the find bar are not in it.
-- Putting the package back only reads: each tab goes to its address as a tab made by a person does,
-- and nothing is done again.
--
-- It is left after every way into the page (`kit.at_end`), as the state stands, and the words written
-- when they stand still (they change with every key). After the page failed and the program showed it
-- again the whole package is put back as well: the tabs are what the person made, not a place the page
-- may have failed at.

local address = require("../lib/address")
local kept = require("../lib/kept")
local kit = require("../lib/kit")
local bar = require("./bar")
local tabs = require("./tabs")

local S, u = kit.S, kit.u

local memory = {}

-- How long the words written stand still before they are left, seconds.
local QUIET = 0.5

-- What is bound, so that a package made of anything is a package of a size (a message is 1 MiB at the most,
-- and these keep it near 600 KB at the most there can be): the tabs, the bytes of an address (a longer one
-- is none: it cannot be cut and stay the address, and the tab comes back blank) and the characters of a
-- title (cut), and the most a name of a tab is ("tab-" and nine figures).
local MOST_TABS = 200
local URL_BYTES = 2048
local TITLE_CHARS = 200
local MOST_KEY = 13
local LEAST_ZOOM, MOST_ZOOM = 0.25, 5

-- The words in the address field as they were last left: the ones being written are told from the ones
-- that were gone to, or dropped.
local M = { drafted = nil }

local function cut(title)
	local length = utf8.len(title)
	if length == nil then
		return ""
	elseif length > TITLE_CHARS then
		return string.sub(title, 1, utf8.offset(title, TITLE_CHARS + 1) - 1)
	end
	return title
end

-- A string of at most `most` bytes that is text, or nil.
local function text(value, most)
	if type(value) == "string" and #value <= most and utf8.len(value) ~= nil then
		return value
	end
	return nil
end

-- --- What is left ---------------------------------------------------------------------------------

local function entries()
	local list = {}
	for _, tab in S.tabs do
		if #list >= MOST_TABS then
			break
		end
		local entry = { key = tab.key }
		local seen = tabs.snapshot(tab)
		if seen ~= nil and seen.url ~= "" and text(seen.url, URL_BYTES) ~= nil then
			entry.url = seen.url
			local title = cut(seen.title)
			if title ~= "" then
				entry.title = title
			end
			entry.zoom = seen.zoom
		end
		list[#list + 1] = entry
	end
	return list
end

-- The addresses of the tabs closed lately, the latest last: the ones that can be left.
local function closed()
	local list = {}
	for index = math.max(1, #S.closed - tabs.MOST_CLOSED + 1), #S.closed do
		local url = text(S.closed[index], URL_BYTES)
		if url ~= nil then
			list[#list + 1] = url
		end
	end
	if #list == 0 then
		return nil
	end
	return list
end

-- The words in the address field while a person writes in it: not once they have gone to an address, nor
-- where the keyboard is elsewhere (the page drops them then).
local function words()
	if S.typed and bar.writing() then
		return text(S.address.value, URL_BYTES)
	end
	return nil
end

-- The package, as the page holds its state now.
local function package()
	return { tabs = entries(), active = S.active, serial = S.serial, closed = closed(), address = words() }
end

-- Leaves the package where it differs from what was left. Nothing is left before the page has its tabs
-- (`S.boot`): that would take them from the program.
function memory.leave()
	if S.boot == nil or #S.tabs == 0 then
		return nil
	end
	local value = package()
	-- (The words are being written where they are others than they were; ones that are gone are not.)
	local writing = value.address ~= nil and value.address ~= M.drafted
	M.drafted = value.address
	kept.keep(value, writing and QUIET or nil)
	return nil
end

-- --- What is put back -----------------------------------------------------------------------------

local function whole(value)
	if type(value) == "number" and value >= 0 and value == math.floor(value) and value < 1e9 then
		return value
	end
	return nil
end

local function zoom_of(value)
	if type(value) == "number" and value >= LEAST_ZOOM and value <= MOST_ZOOM then
		return value
	end
	return nil
end

-- The tabs that were left, each checked: a name of the page's own making that no other tab has, an address
-- that is text and of a size, a title cut and a size the page can ask for. A tab that is not one is let go,
-- and so are the tabs past the most.
local function put_tabs(told)
	if type(told) ~= "table" then
		return nil
	end
	local list, taken = {}, {}
	for _, each in told do
		if #list >= MOST_TABS then
			break
		end
		local key = type(each) == "table" and each.key or nil
		if type(key) == "string" and #key <= MOST_KEY and string.match(key, "^tab%-%d+$") ~= nil and not taken[key] then
			taken[key] = true
			local entry = { key = key }
			local url = text(each.url, URL_BYTES)
			if url ~= nil and url ~= "" then
				entry.url = url
				entry.title = type(each.title) == "string" and cut(each.title) or nil
				entry.zoom = zoom_of(each.zoom)
			end
			list[#list + 1] = entry
		end
	end
	if #list == 0 then
		return nil
	end
	return list
end

-- The addresses of the tabs closed lately: pages of the web, as `tabs.close` keeps them, and no more than it does.
local function put_closed(told)
	local list = {}
	if type(told) ~= "table" then
		return list
	end
	for _, each in told do
		local url = text(each, URL_BYTES)
		if url ~= nil and address.is_page(url) then
			list[#list + 1] = url
		end
	end
	while #list > tabs.MOST_CLOSED do
		table.remove(list, 1)
	end
	return list
end

-- Puts back what the page was left, once the program has answered `boot`. Whether there were tabs to put
-- back: where there were none (the first view of the program, or a package that holds none) the page
-- opens its first tab as it always did.
function memory.restore(was)
	M.drafted = nil
	if type(was) ~= "table" then
		return false
	end
	local list = put_tabs(was.tabs)
	if list == nil then
		return false
	end
	S.closed = put_closed(was.closed)
	tabs.restore(list, type(was.active) == "string" and was.active or nil, whole(was.serial) or 0)
	-- The words written in the address field are put back after the tabs (a tab in front drops them), with
	-- the keyboard in the field, not selected: the next key goes after them, not over them.
	local written = text(was.address, URL_BYTES)
	if written ~= nil then
		S.address.value = written
		S.typed = true
		S.cursor = nil
		S.select_address = false
		kit.gather(u:focus("address"))
		M.drafted = written
	end
	return true
end

return memory
