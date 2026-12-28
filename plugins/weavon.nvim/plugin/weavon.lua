-- Makes the Weavon commands when Neovim loads the plugin. Call
-- require("weavon").setup() to change the options and to lint on save.
if vim.g.loaded_weavon then
  return
end
vim.g.loaded_weavon = true

if vim.fn.has("nvim-0.10") == 0 then
  vim.notify("weavon.nvim needs Neovim 0.10 or later.", vim.log.levels.WARN, { title = "Weavon" })
  return
end

require("weavon").create_commands()
require("weavon").create_autocmds()
