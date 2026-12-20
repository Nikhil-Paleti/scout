if vim.g.loaded_scout then
  return
end
vim.g.loaded_scout = true

local function scout()
  return require("scout")
end

local cmd = vim.api.nvim_create_user_command

cmd("ScoutLive", function(a)
  scout().live({ search = a.args ~= "" and a.args or nil })
end, { nargs = "*", desc = "Scout: live search" })

cmd("Scout", function(a)
  require("scout.search").quickfix(a.args)
end, { nargs = "+", desc = "Scout: search into the quickfix list" })

cmd("ScoutFiles", function(a)
  scout().files({ search = a.args ~= "" and a.args or nil })
end, { nargs = "*", desc = "Scout: find files by name" })

cmd("ScoutFolders", function(a)
  scout().dirs({ search = a.args ~= "" and a.args or nil })
end, { nargs = "*", desc = "Scout: find a folder by name and show it in the explorer" })

cmd("ScoutDir", function(a)
  scout().live_dir({ search = a.args ~= "" and a.args or nil })
end, { nargs = "*", desc = "Scout: live search in the current file's directory" })

cmd("ScoutWord", function()
  scout().word()
end, { range = true, desc = "Scout: word under the cursor" })

cmd("ScoutSym", function(a)
  scout().sym(a.args)
end, { nargs = "?", desc = "Scout: definitions of a name" })

cmd("ScoutCallers", function(a)
  scout().callers(a.args)
end, { nargs = "?", desc = "Scout: call sites of a name" })

cmd("ScoutLink", function(a)
  require("scout.link").copy(a.line1, a.line2)
end, { range = true, desc = "Scout: copy a link to this line at the current commit" })

cmd("ScoutRelated", function()
  scout().related()
end, { desc = "Scout: header, source, test and BUILD target of this file" })

cmd("ScoutIndex", function(a)
  require("scout.daemon").index(require("scout.util").root(), a.args == "rebuild")
end, {
  nargs = "?",
  complete = function()
    return { "rebuild" }
  end,
  desc = "Scout: index this project (or rebuild)",
})

cmd("ScoutStatus", function()
  scout().status()
end, { desc = "Scout: index status" })
