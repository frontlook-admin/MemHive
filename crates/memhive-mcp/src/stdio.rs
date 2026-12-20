use crate::{call_tool, err_text, tool_schemas};
use memhive_core::{MemHiveError, Result, MCP_SERVER_NAME};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::path::Path;

const MAX_FRAME_BYTES: usize = 1_048_576;
const MAX_HEADER_BYTES: usize = 8192;
const MODERN_VERSION: &str = "2026-07-28";
const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
const INSTRUCTIONS: &str = "Pass the current workspace's absolute path or registered project_id if the active project is unclear. Read current knowledge and governing decisions before proposing changes.";

#[derive(Clone, Copy)]
enum Framing {
    JsonLine,
    ContentLength,
}

pub(crate) fn serve(workspace: Option<&Path>) -> Result<()> {
    serve_io(
        &mut std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
        workspace,
    )
}

fn serve_io(
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    workspace: Option<&Path>,
) -> Result<()> {
    while let Some((framing, body)) = read_frame(reader)? {
        let response = match serde_json::from_slice(&body) {
            Ok(message) => handle_message(&message, framing, workspace),
            Err(_) => Some(rpc_error(&Value::Null, -32700, "invalid JSON")),
        };
        if let Some(response) = response {
            write_frame(writer, framing, &response)?;
        }
    }
    Ok(())
}

fn handle_message(message: &Value, framing: Framing, workspace: Option<&Path>) -> Option<Value> {
    let id = message.get("id").unwrap_or(&Value::Null);
    let method = message["method"].as_str();
    if message["jsonrpc"] != "2.0"
        || method.is_none()
        || message
            .get("id")
            .is_some_and(|id| !(id.is_number() || id.is_string()))
    {
        return Some(rpc_error(&Value::Null, -32600, "invalid JSON-RPC request"));
    }
    message.get("id")?;
    let method = method?;
    let params = &message["params"];
    let meta = &params["_meta"];
    let requested = meta[PROTOCOL_VERSION].as_str();
    let modern = method == "server/discover" || meta.get(PROTOCOL_VERSION).is_some();
    if modern {
        if let Some(requested) = requested {
            if requested != MODERN_VERSION {
                return Some(json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32022, "message": "Unsupported protocol version",
                        "data": { "supported": [MODERN_VERSION], "requested": requested } }
                }));
            }
        }
        if requested.is_none() || !meta[CLIENT_CAPABILITIES].is_object() {
            return Some(rpc_error(
                id,
                -32602,
                "MCP protocol version and client capabilities are required",
            ));
        }
    }
    let server = json!({ "name": MCP_SERVER_NAME, "version": env!("CARGO_PKG_VERSION") });
    let mut result = match method {
        "initialize" if !modern => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|version| LEGACY_VERSIONS.contains(version))
                .unwrap_or_else(|| match framing {
                    Framing::JsonLine => LEGACY_VERSIONS[0],
                    Framing::ContentLength => LEGACY_VERSIONS[LEGACY_VERSIONS.len() - 1],
                });
            json!({ "protocolVersion": version, "capabilities": { "tools": {} },
                "serverInfo": server, "instructions": INSTRUCTIONS })
        }
        "server/discover" => json!({ "supportedVersions": [MODERN_VERSION],
            "capabilities": { "tools": {} }, "instructions": INSTRUCTIONS,
            "ttlMs": 0, "cacheScope": "private" }),
        "ping" => json!({}),
        "tools/list" => {
            let mut result =
                json!({ "tools": tool_schemas(modern || matches!(framing, Framing::JsonLine)) });
            if modern {
                result["ttlMs"] = json!(0);
                result["cacheScope"] = json!("private");
            }
            result
        }
        "tools/call" => {
            if !params["name"].is_string()
                || params
                    .get("arguments")
                    .is_some_and(|args| !args.is_object())
            {
                return Some(rpc_error(
                    id,
                    -32602,
                    "tool name and object arguments are required",
                ));
            }
            call_tool(params, workspace).unwrap_or_else(|err| err_text(err.to_string()))
        }
        _ => return Some(rpc_error(id, -32601, "method not found")),
    };
    if modern {
        result["_meta"] = json!({ SERVER_INFO: server });
        result["resultType"] = json!("complete");
    }
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn read_line(reader: &mut impl BufRead, limit: usize) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    reader.take(limit as u64 + 1).read_until(b'\n', &mut line)?;
    if line.len() > limit {
        return Err(MemHiveError::msg("MCP frame exceeds size limit"));
    }
    Ok(line)
}

fn read_frame(reader: &mut impl BufRead) -> Result<Option<(Framing, Vec<u8>)>> {
    loop {
        let line = read_line(reader, MAX_FRAME_BYTES)?;
        if line.is_empty() {
            return Ok(None);
        }
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        let prefix = trimmed
            .split(|byte| *byte == b':')
            .next()
            .unwrap_or_default();
        if prefix.eq_ignore_ascii_case(b"Content-Length")
            || prefix.eq_ignore_ascii_case(b"Content-Type")
        {
            return read_legacy_frame(reader, line).map(Some);
        }
        return Ok(Some((Framing::JsonLine, line)));
    }
}

fn read_legacy_frame(reader: &mut impl BufRead, mut line: Vec<u8>) -> Result<(Framing, Vec<u8>)> {
    let mut length = None;
    let mut remaining = MAX_HEADER_BYTES;
    loop {
        remaining = remaining
            .checked_sub(line.len())
            .ok_or_else(|| MemHiveError::msg("MCP header exceeds size limit"))?;
        let header = std::str::from_utf8(line.trim_ascii())
            .map_err(|_| MemHiveError::msg("invalid MCP header"))?;
        let (name, value) = header
            .split_once(':')
            .ok_or_else(|| MemHiveError::msg("invalid MCP header"))?;
        if name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(MemHiveError::msg("duplicate MCP Content-Length"));
            }
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| MemHiveError::msg("invalid MCP Content-Length"))?,
            );
        }
        line = read_line(reader, remaining)?;
        if line.is_empty() {
            return Err(MemHiveError::msg("incomplete MCP header"));
        }
        if line.trim_ascii().is_empty() {
            break;
        }
    }
    let length = length.ok_or_else(|| MemHiveError::msg("missing MCP Content-Length"))?;
    if length > MAX_FRAME_BYTES {
        return Err(MemHiveError::msg("MCP frame exceeds size limit"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok((Framing::ContentLength, body))
}

fn write_frame(writer: &mut impl Write, framing: Framing, value: &Value) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    if matches!(framing, Framing::ContentLength) {
        write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    }
    writer.write_all(&body)?;
    if matches!(framing, Framing::JsonLine) {
        writer.write_all(b"\n")?;
    }
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_lines(messages: &[Value]) -> Vec<Value> {
        let mut input = Vec::new();
        let mut output = Vec::new();
        for message in messages {
            write_frame(&mut input, Framing::JsonLine, message).unwrap();
        }
        serve_io(&mut input.as_slice(), &mut output, None).unwrap();
        output
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect()
    }

    #[test]
    fn standard_stdio_negotiates_legacy_clients_and_lists_portable_tools() {
        let responses = json_lines(&[
            json!({"jsonrpc":"2.0", "id":1, "method":"initialize",
                "params":{"protocolVersion":"2025-06-18", "capabilities":{}}}),
            json!({"jsonrpc":"2.0", "method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0", "id":2, "method":"tools/list"}),
        ]);
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-06-18");
        let tools = responses[1]["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().all(|tool| {
            let name = tool["name"].as_str().unwrap();
            name.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                && tool["inputSchema"]["properties"]["workspace"]["type"] == "string"
        }));
    }

    #[test]
    fn discovery_and_tools_use_modern_result_shapes() {
        let params = |version| {
            json!({ "_meta": {
                (PROTOCOL_VERSION): version, (CLIENT_CAPABILITIES): {}
            }})
        };
        let responses = json_lines(&[
            json!({"jsonrpc":"2.0", "id":1, "method":"server/discover", "params":params("2030-01-01")}),
            json!({"jsonrpc":"2.0", "id":2, "method":"server/discover", "params":params(MODERN_VERSION)}),
            json!({"jsonrpc":"2.0", "id":3, "method":"tools/list", "params":params(MODERN_VERSION)}),
            json!({"jsonrpc":"2.0", "id":4, "method":"tools/list",
                "params":{"_meta":{(PROTOCOL_VERSION):MODERN_VERSION}}}),
        ]);
        assert_eq!(responses[0]["error"]["code"], -32022);
        assert_eq!(
            responses[1]["result"]["supportedVersions"],
            json!([MODERN_VERSION])
        );
        assert_eq!(
            responses[1]["result"]["_meta"][SERVER_INFO]["name"],
            MCP_SERVER_NAME
        );
        assert_eq!(responses[2]["result"]["resultType"], "complete");
        assert_eq!(responses[2]["result"]["cacheScope"], "private");
        assert!(responses[2]["result"]["tools"].is_array());
        assert_eq!(responses[3]["error"]["code"], -32602);
    }

    #[test]
    fn content_length_clients_receive_byte_framed_responses() {
        let mut input = Vec::new();
        write_frame(
            &mut input,
            Framing::ContentLength,
            &json!({
                "jsonrpc":"2.0", "id":"mémoire", "method":"initialize",
                "params":{"protocolVersion":"2024-11-05"}
            }),
        )
        .unwrap();
        let mut output = Vec::new();
        serve_io(&mut input.as_slice(), &mut output, None).unwrap();
        let (framing, body) = read_frame(&mut output.as_slice()).unwrap().unwrap();
        assert!(matches!(framing, Framing::ContentLength));
        let response: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(response["id"], "mémoire");
        assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
    }

    #[test]
    fn malformed_json_line_does_not_poison_the_next_request() {
        let mut input = b"{oops\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n".as_slice();
        let mut output = Vec::new();
        serve_io(&mut input, &mut output, None).unwrap();
        let responses: Vec<Value> = output
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect();
        assert_eq!(responses[0]["error"]["code"], -32700);
        assert_eq!(responses[1]["id"], 2);
    }
}
