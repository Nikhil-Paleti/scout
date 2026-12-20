-- Headless test of :ScoutRelated (header, source, test, BUILD target),
-- without snacks:
--   nvim --headless -u NONE -c "luafile tests/nvim/related.lua"
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h:h")
vim.opt.rtp:prepend(here)
vim.g.mapleader = " "
vim.cmd("runtime plugin/scout.lua")

local uv = vim.uv or vim.loop
local tmp = vim.fn.tempname()
local repo = tmp .. "/repo"
local files = {
  ["kernels/widget.h"] = { "int draw();" },
  ["kernels/widget.cc"] = { "int draw() { return 1; }" },
  ["kernels/widget_test.cc"] = { "// test" },
  ["misc/lone.cc"] = { "// no header" },
  ["misc/lone.h"] = { "// header" },
  ["kernels/BUILD"] = {
    "cc_library(",
    '    name = "widget",',
    '    srcs = ["widget.cc"],',
    '    hdrs = ["widget.h"],',
    ")",
  },
}
for f, lines in pairs(files) do
  vim.fn.mkdir(vim.fs.dirname(repo .. "/" .. f), "p")
  vim.fn.writefile(lines, repo .. "/" .. f)
end
vim.fn.system({ "git", "init", "-q", repo })
repo = uv.fs_realpath(repo)
vim.env.SCOUT_CACHE_DIR = tmp .. "/cache"
vim.cmd("cd " .. repo)

local failures = 0
local function check(cond, msg)
  if not cond then
    failures = failures + 1
  end
  io.stdout:write((cond and "ok   " or "FAIL ") .. msg .. "\n")
end
local function wait(ms, pred)
  return vim.wait(ms, pred, 20)
end

require("scout").setup({ route_lazyvim_keys = false, index_on_start = false })
check(vim.fn.maparg("<leader>fa", "n", false, true).desc == "Related files (scout)", "<leader>fa mapped")

vim.cmd("edit kernels/widget.cc")
vim.fn.setqflist({}, "r")
vim.cmd("ScoutRelated")
check(wait(5000, function() return #vim.fn.getqflist() > 0 end), ":ScoutRelated fills the list")
local got = vim.tbl_map(function(q)
  return vim.fn.fnamemodify(vim.api.nvim_buf_get_name(q.bufnr), ":t") .. ":" .. q.lnum .. " " .. q.text
end, vim.fn.getqflist())
check(
  vim.deep_equal(got, { "widget.h:1 [header]", "widget_test.cc:1 [test]", "BUILD:1 [build :widget]" }),
  "header, test, BUILD target: " .. table.concat(got, ", ")
)

-- One related file opens straight away.
vim.cmd("cclose")
vim.cmd("edit misc/lone.cc")
vim.cmd("ScoutRelated")
check(wait(5000, function() return vim.api.nvim_buf_get_name(0) == repo .. "/misc/lone.h" end), "one related file opens")

-- A key someone else uses stays theirs.
vim.keymap.set("n", "<leader>xx", "<Nop>", { desc = "mine" })
require("scout").setup({ route_lazyvim_keys = false, index_on_start = false, related_key = "<leader>xx" })
check(vim.fn.maparg("<leader>xx", "n", false, true).desc == "mine", "taken key left alone")

print(failures == 0 and "ALL PASSED" or (failures .. " FAILED"))
vim.cmd((failures == 0 and "qa!" or "cq!"))
