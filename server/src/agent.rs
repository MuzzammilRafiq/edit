use crate::preview::Previews;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        GetSkillRequestParams, GetSkillResult, Implementation, ListResourcesResult,
        ListSkillsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, Resource, ResourceContents, ServerCapabilities, ServerConfig, Skill,
        SkillFrontmatter, SkillResource, SkillResources,
    },
    service::RequestContext,
};
use serde_json::json;

const CURRENT: &str = "edit://preview/current";
const URI: &str = "skill://edit-preview/SKILL.md";
const GUIDE: &str = include_str!("../../.agents/skills/edit-preview/SKILL.md");

fn skill() -> Skill {
    Skill::new(
        URI,
        SkillFrontmatter::new(
            "edit-preview",
            "Author video edits in code and publish playback previews for Edit.",
        ),
        SkillResources::Files(vec![SkillResource::from_bytes(URI, GUIDE.as_bytes())]),
    )
}

#[derive(Clone)]
pub struct Agent {
    pub previews: Previews,
    pub url: String,
}

impl ServerHandler for Agent {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_resources().enable_skills().build())
            .with_server_info(Implementation::new("edit", env!("CARGO_PKG_VERSION")))
            .with_instructions("Author the edit in the host workspace. Read skill://edit-preview/SKILL.md for the workflow and edit://preview/current for the output directory. This is a playback monitor.")
    }
    async fn list_skills(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListSkillsResult, ErrorData> {
        Ok(ListSkillsResult::with_all_items(vec![skill()]))
    }
    async fn get_skill(
        &self,
        req: GetSkillRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<GetSkillResult, ErrorData> {
        if req.uri != URI {
            return Err(ErrorData::resource_not_found("Unknown skill", None));
        }
        Ok(GetSkillResult::new(skill()))
    }
    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![
            Resource::new(URI, "edit-preview").with_mime_type("text/markdown"),
            Resource::new(CURRENT, "Current preview").with_mime_type("application/json"),
        ]))
    }
    async fn read_resource(
        &self,
        req: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let text = match req.uri.as_str() {
            URI => GUIDE.to_owned(),
            CURRENT => json!({
                "previewUrl": self.url,
                "directory": self.previews.0,
                "latest": self.previews.latest().await.map_err(|_| ErrorData::internal_error("Cannot read previews",None))?,
            }).to_string(),
            _ => return Err(ErrorData::resource_not_found("Unknown resource",None))
        };
        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, req.uri)]).into())
    }
}
