-- Headless test of gd and gr: language server first, scout when it has
-- nothing; one result jumps, several fill the quickfix list (no snacks).
--   nvim --headless -u NONE -c "luafile tests/nvim/jump.lua"
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h:h")
vim.opt.rtp:prepend(here)
vim.cmd("runtime plugin/scout.lua")

local uv = vim.uv or vim.loop
local tmp = vim.fn.tempname()
local repo = tmp .. "/repo"
vim.fn.mkdir(repo .. "/src", "p")
vim.fn.writefile({
  "int hello_world(void) { return 1; }",
  "int twice(void) { return 2; }",
  "int main() { return hello_world() + twice(); }",
}, repo .. "/src/a.c")
vim.fn.writefile({
  "int twice(int x) { return x * 2; }",
  "int other() { return hello_world(); }",
}, repo .. "/src/b.c")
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
local function press(keys)
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes(keys, true, true, true), "mx", false)
end
local function at(file, line, col)
  vim.cmd("cclose")
  vim.cmd("edit " .. repo .. "/" .. file)
  vim.api.nvim_win_set_cursor(0, { line, col })
  vim.fn.setqflist({}, "r")
end
local function here_is(file, line)
  return vim.api.nvim_buf_get_name(0) == repo .. "/" .. file and vim.api.nvim_win_get_cursor(0)[1] == line
end

require("scout").setup({ route_lazyvim_keys = false, index_on_start = false, lsp_timeout = 500 })
local util = require("scout.util")
vim.fn.system({ util.bin(), "build", "--quiet" })
check(vim.v.shell_error == 0, "scout build")
local daemon = require("scout.daemon")
check(wait(5000, function() return daemon.indexed(repo) end), "plugin sees the index")
check(vim.fn.maparg("gd", "n", false, true).desc:find("scout") ~= nil, "gd mapped")
check(vim.fn.maparg("gr", "n", false, true).desc:find("scout") ~= nil, "gr mapped")

-- No language server: scout answers.
at("src/a.c", 3, 21) -- on hello_world in main
press("gd")
check(wait(3000, function() return here_is("src/a.c", 1) end), "gd: one definition jumps to it")
at("src/a.c", 3, 38) -- on twice
press("gd")
check(wait(3000, function() return #vim.fn.getqflist() == 2 end), "gd: two definitions fill the list")
at("src/a.c", 1, 5) -- on the hello_world definition
press("gr")
check(wait(3000, function() return #vim.fn.getqflist() == 2 end), "gr: two call sites fill the list")
local texts = vim.tbl_map(function(q) return q.text end, vim.fn.getqflist())
check(texts[1] and texts[1]:find("call in") ~= nil, "gr items say where the call is")
-- <C-o> comes back after a jump.
at("src/a.c", 3, 21)
press("gd")
wait(3000, function() return here_is("src/a.c", 1) end)
press("<C-o>")
check(vim.api.nvim_win_get_cursor(0)[1] == 3, "<C-o> returns from gd")

-- A language server that knows definitions but not references.
local def_target = { uri = vim.uri_from_fname(repo .. "/src/b.c"), range = { start = { line = 0, character = 4 }, ["end"] = { line = 0, character = 9 } } }
local silent = false
local function fake_server(dispatchers)
  local closing = false
  local id = 0
  return {
    request = function(method, _, cb)
      id = id + 1
      local result = nil
      if method == "initialize" then
        result = { capabilities = { definitionProvider = true, referencesProvider = true } }
      elseif method == "textDocument/definition" then
        result = { def_target }
      elseif method == "textDocument/references" then
        result = {}
      end
      if not (silent and method ~= "initialize") then
        vim.schedule(function()
          cb(nil, result)
        end)
      end
      return true, id
    end,
    notify = function() return true end,
    is_closing = function() return closing end,
    terminate = function() closing = true end,
  }
end
at("src/a.c", 3, 38)
local attached = false
vim.api.nvim_create_autocmd("LspAttach", {
  once = true,
  callback = function(ev)
    -- What LazyVim does: its own gd for the buffer.
    vim.keymap.set("n", "gd", function() vim.g.lazyvim_gd = true end, { buffer = ev.buf, desc = "Goto Definition" })
    attached = true
  end,
})
vim.lsp.start({ name = "fake", cmd = fake_server, root_dir = repo })
check(wait(3000, function() return attached end), "fake server attached")
wait(200, function() return false end)
check(vim.fn.maparg("gd", "n", false, true).desc:find("scout") ~= nil, "buffer's own gd is wrapped")
press("gd")
check(wait(3000, function() return here_is("src/b.c", 1) end), "gd: the server's answer wins")
check(vim.g.lazyvim_gd == nil, "the wrapped mapping didn't run in an indexed repo")
at("src/a.c", 1, 5)
press("gr")
check(wait(3000, function() return #vim.fn.getqflist() == 2 end), "gr: server found nothing, scout did")

-- A server that never answers: scout answers after lsp_timeout.
silent = true
at("src/a.c", 3, 38)
press("gd")
check(wait(3000, function() return #vim.fn.getqflist() == 2 end), "gd: slow server, scout answers after the timeout")
silent = false

-- jump = "scout" skips the server.
require("scout.config").options.jump = "scout"
at("src/a.c", 3, 38)
press("gd")
check(wait(3000, function() return #vim.fn.getqflist() == 2 end), "jump=scout: scout answers gd")
require("scout.config").options.jump = "lsp"

-- Outside an indexed repo gd is Vim's own (go to local declaration).
local plain = tmp .. "/plain"
vim.fn.mkdir(plain, "p")
vim.fn.writefile({ "void f() {", "  int count = 0;", "  count++;", "}" }, plain .. "/p.c")
vim.fn.system({ "git", "init", "-q", plain })
for _, c in ipairs(vim.lsp.get_clients and vim.lsp.get_clients() or vim.lsp.get_active_clients()) do
  c.stop(true)
end
vim.cmd("edit " .. plain .. "/p.c")
vim.api.nvim_win_set_cursor(0, { 3, 3 })
check(not daemon.indexed(util.root()), "plain repo isn't indexed")
press("gd")
check(wait(2000, function() return vim.api.nvim_win_get_cursor(0)[1] == 2 end), "gd is Vim's own outside indexed repos")

vim.fn.system({ util.bin(), "stop" })
print(failures == 0 and "ALL PASSED" or (failures .. " FAILED"))
vim.cmd((failures == 0 and "qa!" or "cq!"))
