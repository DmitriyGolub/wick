//! Runs read-only tools for the agent from any thread, so several run at once.

use std::sync::Arc;

use serde_json::Value;
use wick_agent::{ToolReply, ToolRunner};
use wick_plugins::mcp::{PREFIX, Servers};
use wick_tools::ToolContext;

pub struct Reader {
    tools: Arc<ToolContext>,
    servers: Servers,
}

impl Reader {
    pub fn shared(tools: &Arc<ToolContext>, servers: &Servers) -> Arc<dyn ToolRunner> {
        Arc::new(Self {
            tools: Arc::clone(tools),
            servers: servers.clone(),
        })
    }
}

impl ToolRunner for Reader {
    fn run(&self, name: &str, arguments: &Value) -> ToolReply {
        if name.starts_with(PREFIX) {
            return self.servers.call(name, arguments, &self.tools);
        }
        let output = wick_tools::run(name, arguments, &self.tools);
        ToolReply {
            text: output.text,
            is_error: output.is_error,
            images: output.images,
        }
    }
}
