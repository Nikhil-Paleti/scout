-- gd and gr: definitions and references of the name under the cursor.
-- The language server answers first; when it finds nothing, isn't running
-- or is slow, scout's index answers (sym: for gd, calls: for gr). One
-- result jumps, several open a picker.
local config = require("scout.config")
local search = require("scout.search")
local util = require("scout.util")

local M = {}

local methods = { def = "textDocument/definition", refs = "textDocument/references" }

--- Opens one location, keeping the jump list so <C-o> comes back.
local function jump(it)
  vim.cmd("normal! m'")
  local file = vim.fn.fnamemodify(it.filename, ":p")
  if vim.fn.fnamemodify(vim.api.nvim_buf_get_name(0), ":p") ~= file then
    vim.cmd.edit(vim.fn.fnameescape(file))
  end
  local last = vim.api.nvim_buf_line_count(0)
  pcall(vim.api.nvim_win_set_cursor, 0, { math.min(it.lnum, last), math.max(it.col - 1, 0) })
  vim.cmd("normal! zv")
end

--- One result jumps; several go to a picker (snacks) or the quickfix list.
function M.show(items, title, root)
  if #items == 1 then
    return jump(items[1])
  end
  local ok, picker = pcall(require, "scout.pickers.snacks")
  if ok and picker.available() then
    return picker.items(items, { title = title, root = root })
  end
  local qf = {}
  for i, it in ipairs(items) do
    local text = it.text or ""
    qf[i] = vim.tbl_extend("force", it, { text = it.note and (text ~= "" and (text .. "  " .. it.note) or it.note) or text })
  end
  vim.fn.setqflist({}, " ", { title = title, items = qf })
  vim.cmd("botright copen")
end

--- scout's answer: definitions (exact name first) or call sites.
function M.scout(kind, name, root)
  local query = (kind == "def" and "sym:" or "calls:") .. name
  local name_file = vim.api.nvim_buf_get_name(0)
  local near = name_file:sub(1, #root + 1) == root .. "/" and name_file:sub(#root + 2) or nil
  local cmd = search.cmd(query, { root = root, near = near })
  local title = (kind == "def" and "Definitions of " or "Callers of ") .. name
  if not cmd then
    vim.notify("scout: binary not found", vim.log.levels.ERROR)
    return
  end
  util.run(cmd, {}, function(code, out, err)
    if code == 2 then
      vim.notify("scout: " .. vim.trim(err), vim.log.levels.ERROR)
      return
    end
    local all, exact = {}, {}
    for _, line in ipairs(vim.split(out, "\n", { trimempty = true })) do
      local h = search.decode(line)
      if h and h.kind ~= "file" then
        local it = {
          filename = root .. "/" .. h.path,
          lnum = h.line,
          col = h.col,
          text = h.text,
          note = search.note(h),
        }
        all[#all + 1] = it
        if h.symbol == name then
          exact[#exact + 1] = it
        end
      end
    end
    -- sym: also finds longer names that contain this one; for gd only
    -- the exact name counts, unless there is none.
    local items = (kind == "def" and #exact > 0) and exact or all
    if #items == 0 then
      vim.notify("scout: nothing found for " .. name)
      return
    end
    M.show(items, title, root)
  end)
end

--- Asks the attached language servers. cb(items) gets a list, possibly
--- empty; it runs once, after every server answered or on timeout.
local function ask_lsp(kind, buf, cb)
  local get = vim.lsp.get_clients or vim.lsp.get_active_clients
  local clients = get({ bufnr = buf })
  if #clients == 0 then
    return cb({})
  end
  local params = vim.lsp.util.make_position_params(0, clients[1].offset_encoding)
  if kind == "refs" then
    params.context = { includeDeclaration = true }
  end
  local done, pending, items, seen = false, 0, {}, {}
  local function finish()
    if not done then
      done = true
      cb(items)
    end
  end
  local ids = vim.lsp.buf_request(buf, methods[kind], params, function(_, result, ctx)
    if done then
      return
    end
    if result and not vim.tbl_isempty(result) then
      if result.uri or result.targetUri then
        result = { result }
      end
      local client = vim.lsp.get_client_by_id(ctx.client_id)
      local enc = client and client.offset_encoding or "utf-16"
      for _, it in ipairs(vim.lsp.util.locations_to_items(result, enc)) do
        local key = it.filename .. ":" .. it.lnum .. ":" .. it.col
        if not seen[key] then
          seen[key] = true
          items[#items + 1] = it
        end
      end
    end
    pending = pending - 1
    if pending <= 0 then
      finish()
    end
  end)
  pending = vim.tbl_count(ids or {})
  if pending == 0 then
    return finish()
  end
  vim.defer_fn(finish, config.options.lsp_timeout)
end

--- gd (kind "def") or gr (kind "refs") on the word under the cursor.
function M.run(kind)
  local name = vim.fn.expand("<cword>")
  if name == "" then
    return
  end
  local root = util.root()
  if config.options.jump == "scout" then
    return M.scout(kind, name, root)
  end
  local title = (kind == "def" and "Definitions of " or "References to ") .. name
  ask_lsp(kind, vim.api.nvim_get_current_buf(), function(items)
    if #items > 0 then
      return M.show(items, title, root)
    end
    M.scout(kind, name, root)
  end)
end

return M
