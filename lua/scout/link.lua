-- Copy a link to the current line (or selected lines) at the current
-- commit, built from the repo's own git remote, so it works for github.com
-- and a company GitHub Enterprise alike with no host written in here.
local config = require("scout.config")

local M = {}

local function git(dir, args)
  local out = vim.fn.systemlist(vim.list_extend({ "git", "-C", dir }, args))
  if vim.v.shell_error ~= 0 then
    return nil
  end
  return out[1]
end

--- A remote URL as a web base: `git@host:org/repo.git`,
--- `ssh://git@host:22/org/repo`, `https://user@host/org/repo.git` all give
--- `https://host/org/repo`.
function M.web_base(url)
  if not url or url == "" then
    return nil
  end
  url = url:gsub("%.git/?$", ""):gsub("/$", "")
  local host, path = url:match("^[%w+.-]+://([^/]+)/(.+)$")
  if not host then
    host, path = url:match("^[^@/]+@([^:/]+):(.+)$") -- scp style
  end
  if not host then
    return nil
  end
  host = host:gsub("^.*@", ""):gsub(":%d+$", "")
  return "https://" .. host .. "/" .. path:gsub("^/", "")
end

--- `{base}` and friends filled in. GitLab and Bitbucket hosts get their own
--- line syntax; anything else gets GitHub's (also GitHub Enterprise).
function M.format(info)
  local tmpl = config.options.link_format
  if not tmpl then
    local host = info.base:match("^https://([^/]+)") or ""
    local range = info.last ~= info.line
    if host:find("gitlab") then
      tmpl = "{base}/-/blob/{commit}/{path}#L{line}" .. (range and "-{last}" or "")
    elseif host:find("bitbucket") then
      tmpl = "{base}/src/{commit}/{path}#lines-{line}" .. (range and ":{last}" or "")
    else
      tmpl = "{base}/blob/{commit}/{path}#L{line}" .. (range and "-L{last}" or "")
    end
  end
  return (tmpl:gsub("{(%w+)}", function(k)
    local v = info[k]
    return v ~= nil and tostring(v) or nil
  end))
end

local function url_path(p)
  return (p:gsub("[^%w%-%._~/]", function(c)
    return ("%%%02X"):format(c:byte())
  end))
end

--- Link for `file` lines `line`..`last`, or nil and why not.
function M.build(file, line, last)
  local dir = vim.fs.dirname(file)
  local top = git(dir, { "rev-parse", "--show-toplevel" })
  if not top then
    return nil, "not in a git repo"
  end
  local commit = git(dir, { "rev-parse", "HEAD" })
  if not commit then
    return nil, "no commit yet"
  end
  -- The remote the branch tracks, else origin, else the first one.
  local upstream = git(dir, { "rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}" })
  local remote = upstream and upstream:match("^([^/]+)/")
  local remotes = vim.fn.systemlist({ "git", "-C", dir, "remote" })
  if not (remote and vim.tbl_contains(remotes, remote)) then
    remote = vim.tbl_contains(remotes, "origin") and "origin" or remotes[1]
  end
  local base = remote and M.web_base(git(dir, { "remote", "get-url", remote }))
  if not base then
    return nil, "no remote with a web address"
  end
  local uv = vim.uv or vim.loop
  top = uv.fs_realpath(top) or top
  local real = uv.fs_realpath(file) or file
  local rel = real:sub(#top + 2)
  local url = M.format({ base = base, commit = commit, path = url_path(rel), line = line, last = last })
  local notes = {}
  local pushed = false
  if upstream then
    vim.fn.system({ "git", "-C", dir, "merge-base", "--is-ancestor", "HEAD", "@{u}" })
    pushed = vim.v.shell_error == 0
  end
  if not pushed then
    notes[#notes + 1] = "the commit isn't pushed yet, so the link opens once it is"
  end
  vim.fn.system({ "git", "-C", dir, "diff", "--quiet", "HEAD", "--", real })
  if vim.v.shell_error ~= 0 or vim.bo.modified then
    notes[#notes + 1] = "the file has changes since that commit, so lines may differ"
  end
  return url, notes
end

--- Copies the link for the current line, or the selected lines.
function M.copy(line1, line2)
  local file = vim.api.nvim_buf_get_name(0)
  if file == "" then
    return
  end
  local first, last = line1 or vim.fn.line("."), line2 or line1 or vim.fn.line(".")
  local url, notes = M.build(file, math.min(first, last), math.max(first, last))
  if not url then
    vim.notify("scout: no link: " .. notes, vim.log.levels.WARN)
    return
  end
  pcall(vim.fn.setreg, "+", url)
  vim.fn.setreg('"', url)
  local msg = "Copied " .. url
  if #notes > 0 then
    msg = msg .. "\n" .. table.concat(notes, "; ")
  end
  vim.notify(msg, #notes > 0 and vim.log.levels.WARN or vim.log.levels.INFO, { title = "scout" })
  return url
end

return M
