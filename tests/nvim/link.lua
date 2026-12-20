-- Headless test of :ScoutLink (a link to this line at the current commit):
--   nvim --headless -u NONE -c "luafile tests/nvim/link.lua"
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h:h")
vim.opt.rtp:prepend(here)
vim.g.mapleader = " "
vim.cmd("runtime plugin/scout.lua")

local uv = vim.uv or vim.loop
local tmp = uv.fs_realpath(vim.fn.tempname():match("^(.*)/") or "/tmp") .. "/scoutlink" .. uv.hrtime()
local repo = tmp .. "/repo"
vim.fn.mkdir(repo .. "/src/my dir", "p")
vim.fn.writefile({ "a", "b", "c", "d" }, repo .. "/src/my dir/f.go")
local function sh(args)
  local out = vim.fn.system(args)
  assert(vim.v.shell_error == 0, table.concat(args, " ") .. ": " .. out)
  return vim.trim(out)
end
local g = { "git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@t" }
sh({ "git", "init", "-q", "-b", "main", repo })
sh(vim.list_extend(vim.deepcopy(g), { "add", "." }))
sh(vim.list_extend(vim.deepcopy(g), { "commit", "-qm", "one" }))
-- Push to a bare repo, then point the remote at a GitHub-style address.
sh({ "git", "init", "-q", "--bare", tmp .. "/bare.git" })
sh({ "git", "-C", repo, "remote", "add", "origin", tmp .. "/bare.git" })
sh({ "git", "-C", repo, "push", "-q", "-u", "origin", "main" })
sh({ "git", "-C", repo, "remote", "set-url", "origin", "git@github.example.com:team/proj.git" })
local sha = sh({ "git", "-C", repo, "rev-parse", "HEAD" })

local failures = 0
local function check(cond, msg)
  if not cond then
    failures = failures + 1
  end
  io.stdout:write((cond and "ok   " or "FAIL ") .. msg .. "\n")
end

require("scout").setup({ route_lazyvim_keys = false, index_on_start = false })
local link = require("scout.link")
check(vim.fn.maparg("<leader>yl", "n", false, true).desc == "Copy line link (scout)", "<leader>yl mapped")
check(vim.fn.maparg("<leader>yl", "x", false, true).desc == "Copy line link (scout)", "<leader>yl mapped in visual")

-- Remote addresses.
local bases = {
  ["git@github.com:me/proj.git"] = "https://github.com/me/proj",
  ["ssh://git@ghe.corp.example:2222/org/repo.git"] = "https://ghe.corp.example/org/repo",
  ["https://user@github.com/me/proj.git"] = "https://github.com/me/proj",
  ["https://github.com/me/proj/"] = "https://github.com/me/proj",
}
for url, want in pairs(bases) do
  check(link.web_base(url) == want, url .. " -> " .. tostring(link.web_base(url)))
end
check(link.web_base("/local/path/repo.git") == nil, "a local path has no web address")
check(
  link.format({ base = "https://gitlab.com/a/b", commit = "c", path = "x.go", line = 2, last = 4 }) == "https://gitlab.com/a/b/-/blob/c/x.go#L2-4",
  "gitlab style"
)

-- One line, pushed commit: no warning.
local notes = {}
local orig_notify = vim.notify
vim.notify = function(msg, level)
  notes[#notes + 1] = { msg = msg, level = level }
end
vim.cmd("edit " .. vim.fn.fnameescape(repo .. "/src/my dir/f.go"))
vim.api.nvim_win_set_cursor(0, { 3, 0 })
vim.cmd("ScoutLink")
local want = "https://github.example.com/team/proj/blob/" .. sha .. "/src/my%20dir/f.go#L3"
check(vim.fn.getreg('"') == want, "line link: " .. vim.fn.getreg('"'))
check(notes[1] and notes[1].level == vim.log.levels.INFO, "no warning for a pushed, clean file")

-- A range.
vim.cmd("2,4ScoutLink")
check(vim.fn.getreg('"') == want:gsub("#L3$", "#L2-L4"), "range link: " .. vim.fn.getreg('"'))

-- An unpushed commit and a changed file are called out.
vim.fn.writefile({ "a", "b", "c", "d", "e" }, repo .. "/src/my dir/f.go")
sh(vim.list_extend(vim.deepcopy(g), { "commit", "-qam", "two" }))
vim.cmd("edit!")
notes = {}
vim.cmd("ScoutLink")
check(notes[1] and notes[1].msg:find("isn't pushed") ~= nil, "unpushed commit warned")
vim.api.nvim_buf_set_lines(0, 0, 0, false, { "new" })
notes = {}
vim.cmd("ScoutLink")
check(notes[1] and notes[1].msg:find("lines may differ") ~= nil, "changed file warned")

-- A template of your own.
require("scout.config").options.link_format = "{base}/view/{commit}/{path}?line={line}"
vim.cmd("ScoutLink")
check(vim.fn.getreg('"'):find("^https://github.example.com/team/proj/view/") ~= nil, "custom template")
vim.notify = orig_notify

print(failures == 0 and "ALL PASSED" or (failures .. " FAILED"))
vim.cmd((failures == 0 and "qa!" or "cq!"))
