-- scout: indexed code search for Neovim. The editor never indexes or
-- scans: each search is a `scout` child process, and a per-repo
-- background updater keeps the index fresh.
local config = require("scout.config")
local daemon = require("scout.daemon")
local search = require("scout.search")
local util = require("scout.util")

local M = {}

local function snacks()
  local p = require("scout.pickers.snacks")
  return p.available() and p or nil
end

--- Live picker (snacks), or a prompt that fills the quickfix list.
function M.live(opts)
  opts = opts or {}
  local p = snacks()
  if p then
    return p.live(opts)
  end
  vim.ui.input({ prompt = "Scout: ", default = opts.search }, function(q)
    if q and q ~= "" then
      search.quickfix(q, vim.tbl_extend("force", { box = true }, opts))
    end
  end)
end

--- Results of one query: a picker if snacks is there, else quickfix.
function M.pick(query, opts)
  opts = opts or {}
  local p = snacks()
  if p then
    return p.query(query, opts)
  end
  search.quickfix(query, opts)
end

--- The word under the cursor (or the selection), as a literal.
function M.word()
  local w, whole = util.word_or_selection()
  if w == "" then
    return
  end
  M.pick(w, { fixed = true, word = whole, contents_only = true, title = "Scout " .. w })
end

--- Directory of the current buffer, relative to the root (Google Code
--- Search's `.`: search in the current directory).
local function buf_dir(root)
  local name = vim.api.nvim_buf_get_name(0)
  if name == "" or name:sub(1, #root + 1) ~= root .. "/" then
    return nil
  end
  local rel = vim.fn.fnamemodify(name:sub(#root + 2), ":h")
  return rel ~= "." and rel or nil
end

--- Live search limited to the current file's directory.
function M.live_dir(opts)
  opts = opts or {}
  local root = util.root()
  local dir = opts.dir or buf_dir(root)
  local p = snacks()
  if p then
    return p.live({ dir = dir, search = opts.search })
  end
  vim.ui.input({ prompt = "Scout in " .. (dir or ".") .. "/: " }, function(q)
    if q and q ~= "" then
      search.quickfix(search.dir_filter(dir) .. q, {})
    end
  end)
end

--- Find files by name: a snacks picker over every indexed path, or a
--- prompt for `scout files QUERY` and a list to pick from.
function M.files(opts)
  opts = opts or {}
  local p = snacks()
  if p then
    return p.files(opts)
  end
  local root = util.root()
  local function run(q)
    local cmd = search.files_cmd(q, { root = root })
    if not cmd then
      vim.notify("scout: binary not found", vim.log.levels.ERROR)
      return
    end
    util.run(cmd, {}, function(code, out, err)
      if code == 2 then
        vim.notify("scout: " .. vim.trim(err), vim.log.levels.ERROR)
        return
      end
      local paths = vim.split(out, "\n", { trimempty = true })
      if #paths == 0 then
        vim.notify("scout: no files match " .. q)
        return
      end
      vim.ui.select(paths, { prompt = "Scout files" }, function(choice)
        if choice then
          vim.cmd.edit(vim.fn.fnameescape(root .. "/" .. choice))
        end
      end)
    end)
  end
  if opts.search and opts.search ~= "" then
    return run(opts.search)
  end
  vim.ui.input({ prompt = "Scout files: " }, function(q)
    if q and q ~= "" then
      run(q)
    end
  end)
end

local function name_arg(arg)
  if arg and arg ~= "" then
    return arg
  end
  return vim.fn.expand("<cword>")
end

--- Definitions of a name (default: word under the cursor).
function M.sym(name)
  name = name_arg(name)
  if name ~= "" then
    M.pick("sym:" .. name, { title = "Definitions of " .. name })
  end
end

--- Call sites of a name (default: word under the cursor). Matched by name,
--- so same-named functions mix.
function M.callers(name)
  name = name_arg(name)
  if name ~= "" then
    M.pick("calls:" .. name, { title = "Callers of " .. name })
  end
end

--- The current file's header, source, test and BUILD target: one opens,
--- several go to a picker.
function M.related()
  local file = vim.api.nvim_buf_get_name(0)
  local bin = util.bin()
  if file == "" or not bin then
    return
  end
  file = util.uv.fs_realpath(file) or file
  local root = util.root()
  util.run({ bin, "related", "--json", "--root", root, "--", file }, {}, function(code, out, err)
    if code == 2 then
      vim.notify("scout: " .. vim.trim(err), vim.log.levels.ERROR)
      return
    end
    local items = {}
    for _, line in ipairs(vim.split(out, "\n", { trimempty = true })) do
      local ok, r = pcall(vim.json.decode, line)
      if ok and type(r) == "table" and r.type == "related" then
        local t = r.target ~= vim.NIL and r.target or nil
        items[#items + 1] = {
          filename = root .. "/" .. r.path,
          lnum = r.line,
          col = 1,
          text = "",
          note = "[" .. r.kind .. (t and (" :" .. t) or "") .. "]",
        }
      end
    end
    if #items == 0 then
      vim.notify("scout: no related files for " .. vim.fn.fnamemodify(file, ":t"))
      return
    end
    require("scout.jump").show(items, "Related to " .. vim.fn.fnamemodify(file, ":t"), root)
  end)
end

function M.status()
  local bin = util.bin()
  if not bin then
    vim.notify("scout: binary not found", vim.log.levels.ERROR)
    return
  end
  util.run({ bin, "status", "--root", util.root() }, {}, function(_, out, err)
    vim.notify(vim.trim(out ~= "" and out or err), vim.log.levels.INFO, { title = "scout" })
  end)
end

local function route_keys()
  local routes = {
    { "<leader>/", "n", function() M.live() end },
    { "<leader>sg", "n", function() M.live() end },
    { "<leader>sw", "n", M.word },
    { "<leader>sw", "x", M.word },
    -- LazyVim's find files (root dir).
    { "<leader><space>", "n", function() M.files() end },
    { "<leader>ff", "n", function() M.files() end },
  }
  for _, r in ipairs(routes) do
    local lhs, mode, fn = r[1], r[2], r[3]
    local orig = vim.fn.maparg(lhs, mode, false, true)
    -- Only take over keys something already uses for grep (LazyVim).
    if orig and orig.lhs then
      vim.keymap.set(mode, lhs, function()
        if daemon.indexed(util.root()) then
          return fn()
        end
        if orig.callback then
          return orig.callback()
        end
        local keys = vim.api.nvim_replace_termcodes(orig.rhs or "", true, true, true)
        vim.api.nvim_feedkeys(keys, orig.noremap == 1 and "n" or "m", false)
      end, { desc = (orig.desc or "Search") .. " (scout when indexed)", silent = true })
    end
  end
end

local jump_keys = {
  { "gd", "def", "Go to definition (scout when indexed)" },
  { "gr", "refs", "References (scout when indexed)" },
}

--- Runs what a key did before scout took it: a mapping, or Vim's own.
local function run_orig(lhs, orig)
  if orig and orig.lhs then
    if orig.callback then
      return orig.callback()
    end
    local keys = vim.api.nvim_replace_termcodes(orig.rhs or "", true, true, true)
    return vim.api.nvim_feedkeys(keys, orig.noremap == 1 and "n" or "m", false)
  end
  vim.api.nvim_feedkeys(lhs, "n", false)
end

--- `buf`'s own normal-mode mapping of `lhs`, if it has one.
local function buf_map(buf, lhs)
  for _, m in ipairs(vim.api.nvim_buf_get_keymap(buf, "n")) do
    if m.lhs == lhs then
      m.buffer = 1
      return m
    end
  end
end

--- gd and gr: in an indexed repo the language server, then scout; else
--- whatever the key did before. buf: wrap that buffer's own mapping
--- (LazyVim sets gd and gr per buffer when a server attaches).
local function map_jump(buf)
  if not config.options.jump then
    return
  end
  for _, k in ipairs(jump_keys) do
    local lhs, kind, desc = k[1], k[2], k[3]
    local orig = buf and buf_map(buf, lhs) or (not buf and vim.fn.maparg(lhs, "n", false, true)) or nil
    local ours = orig and orig.desc == desc
    -- For a buffer, only its own mapping: the global one already applies.
    local skip = ours or (buf and not orig)
    if not skip then
      vim.keymap.set("n", lhs, function()
        if daemon.indexed(util.root()) then
          return require("scout.jump").run(kind)
        end
        run_orig(lhs, orig)
      end, { buffer = buf, desc = desc, silent = true, nowait = orig and orig.nowait == 1 or nil })
    end
  end
end

local function route_jump()
  if not config.options.jump then
    return
  end
  map_jump(nil)
  vim.api.nvim_create_autocmd({ "LspAttach", "BufEnter" }, {
    group = vim.api.nvim_create_augroup("scout_jump", { clear = true }),
    callback = function(ev)
      -- After the attach handlers have set their own keys.
      vim.schedule(function()
        if vim.api.nvim_buf_is_valid(ev.buf) then
          map_jump(ev.buf)
        end
      end)
    end,
  })
end

--- `dir` relative to `root`: "" for the root itself, nil when outside it.
local function rel_to(root, dir)
  dir = util.uv.fs_realpath(dir) or dir
  if dir == root then
    return ""
  end
  if dir:sub(1, #root + 1) == root .. "/" then
    return dir:sub(#root + 2)
  end
end

--- The nearest indexed git root holding `dir`. A submodule or nested repo
--- has its own .git but is searched through the outer repo's index.
local function indexed_root(dir)
  local root = util.git_root(dir)
  while root and not daemon.indexed(root) do
    local parent = vim.fs.dirname(root)
    root = parent ~= root and util.git_root(parent) or nil
  end
  return root
end

--- The snacks explorer whose list window shows `buf`.
local function explorer_for(buf)
  for _, p in ipairs(require("snacks").picker.get({ source = "explorer" })) do
    if p.list and p.list.win and p.list.win.buf == buf then
      return p
    end
  end
end

--- In the snacks explorer, <leader>/ greps the highlighted folder (or the
--- highlighted file's folder). In an indexed repo it runs scout's live search
--- in that folder instead; elsewhere the explorer's own mapping runs.
local function route_explorer_buf(buf)
  if not vim.api.nvim_buf_is_valid(buf) or not explorer_for(buf) then
    return
  end
  local lhs = "<leader>/"
  local orig = vim.api.nvim_buf_call(buf, function()
    return vim.fn.maparg(lhs, "n", false, true)
  end)
  if not (orig and orig.lhs and orig.buffer == 1) or orig.desc == "Search folder (scout when indexed)" then
    return
  end
  vim.keymap.set("n", lhs, function()
    local p = explorer_for(buf)
    local item = p and p:current()
    local dir = item and require("snacks.picker.util").dir(item)
    local root = dir and indexed_root(dir)
    local rel = root and rel_to(root, dir)
    if rel then
      return M.live({ root = root, dir = rel ~= "" and rel or nil })
    end
    if orig.callback then
      return orig.callback()
    end
    local keys = vim.api.nvim_replace_termcodes(orig.rhs or "", true, true, true)
    vim.api.nvim_feedkeys(keys, orig.noremap == 1 and "n" or "m", false)
  end, { buffer = buf, desc = "Search folder (scout when indexed)", silent = true, nowait = true })
end

--- Runs a mapping found with maparg: its callback, or its keys typed now.
local function run_map(m)
  if m.callback then
    return m.callback()
  end
  local keys = vim.api.nvim_replace_termcodes(m.rhs or "", true, true, true)
  vim.api.nvim_feedkeys(keys, (m.noremap == 1 and "n" or "m") .. "x", false)
end

local function open_explorer()
  local Snacks = require("snacks")
  local key = config.options.explorer_key
  local m = key and vim.fn.maparg(key, "n", false, true)
  local function get()
    return Snacks.picker.get({ source = "explorer" })[1]
  end
  if m and m.lhs then
    -- Your own explorer key, so it opens as you set it up (e.g. a popup).
    -- snacks lists a picker only once it shows, so wait for that.
    pcall(run_map, m)
    vim.wait(1000, function()
      return get() ~= nil
    end, 10)
  end
  local p = get() or Snacks.explorer.open()
  -- Let it list its folder first, or the reveal races its first load.
  vim.wait(2000, function()
    return p.closed or (not p:is_active() and #p:items() > 0)
  end, 10)
  return get() or p
end

--- Shows `path` (a folder, absolute) in the snacks explorer: opens the
--- explorer if needed, expands the folder and puts the cursor on it.
--- Without snacks it opens the folder with :edit.
function M.reveal(path)
  local ok, Snacks = pcall(require, "snacks")
  if not (ok and Snacks.explorer and Snacks.picker) then
    return vim.cmd.edit(vim.fn.fnameescape(path))
  end
  local explorer = Snacks.picker.get({ source = "explorer" })[1] or open_explorer()
  if not explorer then
    return vim.cmd.edit(vim.fn.fnameescape(path))
  end
  if Snacks.explorer.reveal then
    Snacks.explorer.reveal({ file = path })
  else
    -- Older snacks: no reveal(); open the folder and move to it.
    local Tree = require("snacks.explorer.tree")
    Tree:open(path)
    require("snacks.explorer.actions").update(explorer, { target = path, refresh = true })
  end
  -- A freshly opened explorer can put its cursor back on top after its
  -- first load; once the folder is listed, move to it again.
  local Actions = require("snacks.explorer.actions")
  vim.wait(2000, function()
    if explorer.closed then
      return true
    end
    local shown = explorer.list and explorer.list.win and explorer.list.win:valid()
    return shown and not explorer:is_active() and Actions.reveal(explorer, path)
  end, 10)
  if explorer.focus then
    explorer:focus("list")
  elseif explorer.list and explorer.list.win then
    explorer.list.win:focus()
  end
  return explorer
end

--- Find a folder by name and show it in the explorer. From inside the
--- explorer it searches the repo the explorer is showing.
function M.dirs(opts)
  opts = opts or {}
  local root = opts.root
  if not root then
    local ok = pcall(require, "snacks")
    local p = ok and explorer_for(vim.api.nvim_get_current_buf())
    local cwd = p and p:cwd()
    root = (cwd and indexed_root(cwd)) or util.root()
  end
  local confirm = opts.confirm or M.reveal
  local p = snacks()
  if p then
    return p.dirs({ root = root, search = opts.search, confirm = confirm })
  end
  local cmd = require("scout.search").files_cmd(opts.search, { root = root, dirs = true })
  if not cmd then
    vim.notify("scout: binary not found", vim.log.levels.ERROR)
    return
  end
  util.run(cmd, {}, function(code, out, err)
    if code == 2 then
      vim.notify("scout: " .. vim.trim(err), vim.log.levels.ERROR)
      return
    end
    local dirs = vim.split(out, "\n", { trimempty = true })
    if #dirs == 0 then
      vim.notify("scout: no folders match " .. (opts.search or ""))
      return
    end
    vim.ui.select(dirs, { prompt = "Scout folders" }, function(choice)
      if choice then
        confirm(root .. "/" .. choice)
      end
    end)
  end)
end

local function map_dirs_key()
  local key = config.options.dirs_key
  if not key or key == "" then
    return
  end
  local m = vim.fn.maparg(key, "n", false, true)
  if m and m.lhs and m.desc ~= "Find folder (scout)" then
    return -- Something else uses it; leave it alone.
  end
  vim.keymap.set("n", key, function()
    M.dirs()
  end, { desc = "Find folder (scout)", silent = true })
end

local function map_link_key()
  local key = config.options.link_key
  if not key or key == "" then
    return
  end
  for _, mode in ipairs({ "n", "x" }) do
    local m = vim.fn.maparg(key, mode, false, true)
    if not (m and m.lhs and m.desc ~= "Copy line link (scout)") then
      vim.keymap.set(mode, key, mode == "n" and "<cmd>ScoutLink<cr>" or ":ScoutLink<cr>", {
        desc = "Copy line link (scout)",
        silent = true,
      })
    end
  end
end

local function map_related_key()
  local key = config.options.related_key
  if not key or key == "" then
    return
  end
  local m = vim.fn.maparg(key, "n", false, true)
  if m and m.lhs and m.desc ~= "Related files (scout)" then
    return -- Something else uses it; leave it alone.
  end
  vim.keymap.set("n", key, function()
    M.related()
  end, { desc = "Related files (scout)", silent = true })
end

local function route_explorer()
  vim.api.nvim_create_autocmd("FileType", {
    group = vim.api.nvim_create_augroup("scout_explorer", { clear = true }),
    pattern = "snacks_picker_list",
    callback = function(ev)
      -- After snacks has set the list window's own keys.
      vim.schedule(function()
        route_explorer_buf(ev.buf)
      end)
    end,
  })
end

--- Starts the indexer for the current file's repo, else cwd's.
local function index_here()
  local name = vim.api.nvim_buf_get_name(0)
  daemon.start(util.git_root(name ~= "" and vim.fs.dirname(name) or nil))
end

local function autocmds()
  local g = vim.api.nvim_create_augroup("scout", { clear = true })
  local cfg = config.options
  if cfg.notify_on_save then
    vim.api.nvim_create_autocmd("BufWritePost", {
      group = g,
      callback = function(ev)
        local file = vim.api.nvim_buf_get_name(ev.buf)
        if file == "" then
          return
        end
        local root = util.root(ev.buf)
        if daemon.indexed(root) then
          daemon.notify(root, util.uv.fs_realpath(file) or file)
        end
      end,
    })
  end
  if cfg.reconcile_on_focus then
    vim.api.nvim_create_autocmd("FocusGained", {
      group = g,
      callback = function()
        local root = util.root()
        if daemon.indexed(root) then
          daemon.reconcile(root)
        end
      end,
    })
  end
  if cfg.index_on_start then
    vim.api.nvim_create_autocmd("VimEnter", { group = g, callback = index_here })
    vim.api.nvim_create_autocmd("DirChanged", {
      group = g,
      callback = function()
        daemon.start(util.git_root())
      end,
    })
  end
  -- Learn whether a project is indexed before the first keypress.
  vim.api.nvim_create_autocmd({ "BufEnter", "DirChanged" }, {
    group = g,
    callback = function()
      daemon.indexed(util.root())
    end,
  })
end

function M.setup(opts)
  config.setup(opts)
  autocmds()
  if config.options.route_lazyvim_keys then
    route_keys()
    route_explorer()
  end
  map_dirs_key()
  map_link_key()
  map_related_key()
  route_jump()
  daemon.indexed(util.root())
  -- Loaded after startup (lazy.nvim's VeryLazy): VimEnter has passed.
  if config.options.index_on_start and vim.v.vim_did_enter == 1 then
    vim.schedule(index_here)
  end
end

return M
